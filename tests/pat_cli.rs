//! The `pat` command end to end on a temporary project with a path
//! dependency: new, check, fmt, run, build, and the built binary.

use std::path::{Path, PathBuf};
use std::process::Command;

mod portable;
use portable::{here, shell, tools};

fn pat(dir: &PathBuf, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(dir).output().expect("cannot run pat");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// A symbolic link at `path` to `target`.
fn link(target: &str, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    match path.parent().unwrap().join(target).is_dir() {
        true => std::os::windows::fs::symlink_dir(target, path).unwrap(),
        false => std::os::windows::fs::symlink_file(target.replace('/', "\\"), path).unwrap(),
    }
}

/// The file name of the shared library `name`.
fn shared_library(name: &str) -> String {
    format!("{}{}{}", std::env::consts::DLL_PREFIX, name, std::env::consts::DLL_SUFFIX)
}

/// The libraries that a C program linking a static library of pat's gives
/// (spec/ownership.md, "extern").
const RUNTIME_LIBS: &[&str] = if cfg!(windows) { &["-pthread", "-lbcrypt", "-lws2_32", "-lcrypt32"] } else { &["-pthread", "-lm", "-lz"] };

/// A program's standard output, its lines ended as pat's (a C program on
/// Windows writes `\r\n`).
fn lines_of(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    if cfg!(windows) { text.replace("\r\n", "\n") } else { text.to_string() }
}

/// A command's output, the paths in it written with `/`.
fn with_slashes(out: String) -> String {
    if cfg!(windows) { out.replace('\\', "/") } else { out }
}

/// What `pat test` says of a test that called `abort` (no signal ends a
/// process on Windows: its status is 3).
const KILLED: &str = if cfg!(windows) { "test_c ... FAILED" } else { "(terminated: signal: 6 (SIGABRT)" };

/// Each tool says its version and the commit it was built from.
#[test]
fn the_tools_say_their_version() {
    for (tool, bin) in [("pat", env!("CARGO_BIN_EXE_pat")), ("patc", env!("CARGO_BIN_EXE_patc")), ("patfmt", env!("CARGO_BIN_EXE_patfmt")), ("pat-lsp", env!("CARGO_BIN_EXE_pat-lsp"))] {
        let o = Command::new(bin).arg("--version").output().unwrap();
        let out = String::from_utf8(o.stdout).unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{}", tool);
        let rest = out.trim_end().strip_prefix(&format!("{} {}", tool, env!("CARGO_PKG_VERSION"))).unwrap_or_else(|| panic!("{}", out));
        let commit = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')'));
        assert!(rest.is_empty() || commit.is_some_and(|c| c.len() == 7 && c.bytes().all(|b| b.is_ascii_hexdigit())), "{}", out);
    }
}

/// A source file, pat.toml and pat.lock may start with a byte order mark,
/// as Windows PowerShell writes one: the program runs the same in every
/// mode, an error keeps its place, and the formatter keeps the mark.
#[test]
fn a_file_may_start_with_a_byte_order_mark() {
    let dir = std::env::temp_dir().join(format!("pat_mark_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (ok, _, err) = pat(&dir, &["new", "marked"]);
    assert!(ok, "{}", err);
    let dir = dir.join("marked");
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), format!("\u{feff}{}", text)).unwrap();
    write("pat.toml", &std::fs::read_to_string(dir.join("pat.toml")).unwrap());
    write("src/words.pat", "\"\"\"Words.\"\"\"\n\nWORD = \"h\u{e9}llo\"\n");
    let main = "\"\"\"Marked.\"\"\"\n\nfrom words import WORD\n\ndef hello() -> str:\n    \"\"\"The word.\n\n    returns: it.\n    \"\"\"\n    return WORD\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(hello())\n";
    write("src/main.pat", main);
    for args in [&["run"][..], &["run", "--interp"], &["run", "src/main.pat"]] {
        assert_eq!(pat(&dir, args), (true, "h\u{e9}llo\n".to_string(), String::new()), "{:?}", args);
    }
    let (ok, out, err) = pat(&dir, &["check"]);
    assert!(ok, "{}{}", out, err);
    let (ok, _, err) = pat(&dir, &["build"]);
    assert!(ok, "{}", err);
    let o = Command::new(dir.join("target/debug").join(format!("marked{}", std::env::consts::EXE_SUFFIX))).output().unwrap();
    assert_eq!(lines_of(&o.stdout), "h\u{e9}llo\n");
    write("src/main.pat", &main.replace("print(hello())", "print( hello() )"));
    let (ok, out, err) = pat(&dir, &["fmt"]);
    assert!(ok && out.contains("formatted 1 file(s)"), "{}{}", out, err);
    assert_eq!(std::fs::read_to_string(dir.join("src/main.pat")).unwrap(), format!("\u{feff}{}", main));
    write("wrong.pat", "x = $\n");
    let (ok, _, err) = pat(&dir, &["run", "wrong.pat"]);
    assert!(!ok && err.contains("wrong.pat:1:5: error: unexpected character '$'"), "{}", err);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn project_commands() {
    let base = std::env::temp_dir().join(format!("pat_cli_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    // the dependency package
    let (ok, _, err) = pat(&base, &["new", "geo"]);
    assert!(ok, "{}", err);
    std::fs::write(
        base.join("geo/vectors.pat"),
        "\"\"\"Vectors.\"\"\"\n\ndef dbl(n: int) -> int:\n    \"\"\"Double.\n\n    n: the number.\n    returns: 2n.\n    \"\"\"\n    return n * 2\n",
    )
    .unwrap();
    // the app
    let (ok, _, err) = pat(&base, &["new", "app"]);
    assert!(ok, "{}", err);
    let app = base.join("app");
    std::fs::write(app.join("pat.toml"), "[package]\nname = \"app\"\nentry = \"main.pat\"\n\n[dependencies]\ngeo = { path = \"../geo\" }\n").unwrap();
    // unformatted on purpose: `pat fmt` fixes it
    std::fs::write(app.join("main.pat"), "\"\"\"App.\"\"\"\n\nfrom geo.vectors import dbl\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(dbl( 21 ))\n").unwrap();
    let (ok, out, err) = pat(&app, &["fmt"]);
    assert!(ok, "{}", err);
    assert!(out.contains("formatted 1 file(s)"), "{}", out);
    assert!(std::fs::read_to_string(app.join("main.pat")).unwrap().contains("print(dbl(21))"));
    let (ok, out, err) = pat(&app, &["check"]);
    assert!(ok, "{}", err);
    assert!(out.contains("checked OK (2 module(s))"), "{}", out);
    let (ok, out, err) = pat(&app, &["run"]);
    assert!(ok, "{}", err);
    assert_eq!(out, "42\n");
    let (ok, out, err) = pat(&app, &["build"]);
    assert!(ok, "{}", err);
    assert!(out.contains("built "), "{}", out);
    let bin = app.join("target/debug/app");
    let run = Command::new(&bin).output().expect("cannot run the built binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    let _ = std::fs::remove_dir_all(&base);
}

/// A call missing an argument is the checker's error, at its file and
/// line, naming the parameter: under `pat check` (in the entry's
/// program, and in a file of tests/ the entry does not import), `pat
/// build`, `pat run`, `pat run --interp`, `pat test` and `patc`.
#[test]
fn missing_arguments_reported_at_their_line() {
    let base = std::env::temp_dir().join(format!("pat_cli_missing_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let (ok, _, err) = pat(&base, &["new", "miss"]);
    assert!(ok, "{}", err);
    let app = base.join("miss");
    std::fs::write(app.join("pat.toml"), "[package]\nname = \"miss\"\nentry = \"src/sum.pat\"\n").unwrap();
    let lib = "\"\"\"Sums.\"\"\"\n\ndef f(a: int, b: int) -> int:\n    \"\"\"Add.\n\n    a: one.\n    b: two.\n    returns: the sum.\n    \"\"\"\n    return a + b\n\ndef main():\n    \"\"\"Call f.\"\"\"\n    print(f(1, 2))\n";
    std::fs::write(app.join("src/sum.pat"), lib).unwrap();
    std::fs::write(app.join("tests/test_sum.pat"), "\"\"\"Tests.\"\"\"\n\nfrom miss.sum import f\n\ndef test_f():\n    \"\"\"One argument.\"\"\"\n    assert f(1) == 1\n").unwrap();
    let test = patc::paths::canonical(&app.join("tests/test_sum.pat")).unwrap();
    let (ok, _, err) = pat(&app, &["check"]);
    assert!(!ok);
    assert!(err.contains(&format!("{}:7:12: error: missing argument `b` to `f`", test.display())), "{}", err);
    let (ok, out, err) = pat(&app, &["test"]);
    assert!(!ok);
    assert!(format!("{}{}", out, err).contains("test_sum.pat:7:12: error: missing argument `b` to `f`"), "{}{}", out, err);
    // the entry's own call
    std::fs::write(app.join("tests/test_sum.pat"), "\"\"\"Tests.\"\"\"\n\nfrom miss.sum import f\n\ndef test_f():\n    \"\"\"Two arguments.\"\"\"\n    assert f(1, 2) == 3\n").unwrap();
    let (ok, out, err) = pat(&app, &["check"]);
    assert!(ok, "{}", err);
    // the other files: tests/test_sum.pat, and `pat new`'s src/main.pat
    // and tests/test_main.pat
    assert!(out.contains("miss: checked OK (1 module(s)) and 3 other file(s)"), "{}", out);
    std::fs::write(app.join("src/sum.pat"), lib.replace("f(1, 2)", "f(1)")).unwrap();
    let want = "14:11: error: missing argument `b` to `f`";
    for args in [&["check"][..], &["run", "src/sum.pat"][..], &["run", "--interp", "src/sum.pat"][..]] {
        let (ok, _, err) = pat(&app, args);
        assert!(!ok && err.contains(&format!("sum.pat:{}", want)), "{:?}: {}", args, err);
    }
    // `pat build` and `patc` write the location as the checker does
    // (fixed bug: they wrote `sum.pat: error: 14:11: ...`)
    for args in [&["build"][..], &["build", "--release"][..]] {
        let (ok, _, err) = pat(&app, args);
        assert!(!ok && err.contains(&format!("sum.pat:{}", want)), "{:?}: {}", args, err);
    }
    assert!(!err.contains("MIR lowering"), "{}", err);
    for extra in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["src/sum.pat", "-o", "sum"]).args(extra).current_dir(&app).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(!st.status.success() && err.contains(&format!("src/sum.pat:{}", want)), "patc {:?}: {}", extra, err);
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// `pat run` compiles in memory and runs in-process (the JIT); `pat run
/// --interp` interprets: the same output, arguments, exit code and
/// error report, and the JIT needs no C compiler at run time.
#[test]
fn run_jit_and_interp_agree() {
    let dir = std::env::temp_dir().join(format!("pat_cli_jit_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "\"\"\"JIT.\"\"\"\n\nfrom std.args import argv\n\nclass P:\n    \"\"\"A point.\n\n    x: the abscissa.\n    \"\"\"\n    x: int\n\n    def drop(own self):\n        \"\"\"Announce.\"\"\"\n        print(\"drop\", self.x)\n\ndef fib(n: int) -> int:\n    \"\"\"Naive.\n\n    n: the index.\n    returns: fib(n).\n    \"\"\"\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var p = P(4)\n    var d: dict[str, int] = {\"a\": 1}\n    print(argv(), fib(20), p.x, d, [x * x for x in range(4)])\n";
    std::fs::write(dir.join("jit.pat"), src).unwrap();
    let fail = "\"\"\"Fail.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs: list[int] = [1]\n    print(\"before\")\n    print(xs[3])\n";
    std::fs::write(dir.join("fail.pat"), fail).unwrap();
    let (ok_j, out_j, err_j) = pat(&dir, &["run", "jit.pat", "one", "two"]);
    let (ok_i, out_i, _) = pat(&dir, &["run", "--interp", "jit.pat", "one", "two"]);
    assert!(ok_j && ok_i, "{}", err_j);
    assert_eq!(out_j, out_i);
    assert_eq!(out_j, "[one, two] 6765 4 {a: 1} [0, 1, 4, 9]\ndrop 4\n");
    let (ok_j, out_j, err_j) = pat(&dir, &["run", "fail.pat"]);
    let (ok_i, out_i, err_i) = pat(&dir, &["run", "--interp", "fail.pat"]);
    assert!(!ok_j && !ok_i);
    assert_eq!(out_j, out_i);
    assert_eq!(err_j, err_i);
    assert_eq!(err_j, "panic: IndexError: list index out of bounds\n");
    // no C compiler reachable: the JIT still runs
    let out = Command::new(env!("CARGO_BIN_EXE_pat"))
        .args(["run", "jit.pat"])
        .current_dir(&dir)
        .env_clear()
        .env("PATH", "/nonexistent")
        .output()
        .expect("cannot run pat");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "[] 6765 4 {a: 1} [0, 1, 4, 9]\ndrop 4\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task that panics while holding a lock leaves it poisoned: a later
/// `lock()` panics with `PoisonError` instead of hanging (the JIT) or
/// handing over the half-updated value (the interpreter); a lock read
/// by a panicking task stays usable. (Main waits once, in `recv`: the
/// interpreter runs the failing task there, the oldest runnable one.)
#[test]
fn a_panic_poisons_the_locks_it_holds() {
    let dir = std::env::temp_dir().join(format!("pat_cli_poison_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("poison.pat"), "\"\"\"A task panics while holding a lock: the lock is poisoned.\"\"\"\nfrom std.sync import Arc, Mutex\n\ndef work(m: Arc[Mutex[list[int]]]) -> int:\n    \"\"\"Update the shared list, then fail halfway.\n\n    m: the shared list.\n    returns: never: it panics while holding the lock.\n    \"\"\"\n    var g = m.lock()\n    g.append(1)\n    var xs: list[int] = []\n    return xs[5]\n\ndef ping(c: Channel[int]):\n    \"\"\"Send one item.\n\n    c: the channel.\n    \"\"\"\n    c.send(1)\n\ndef main():\n    \"\"\"Lock until the failed task's poisoning shows.\"\"\"\n    var m = Arc(Mutex([0]))\n    var ok = Arc(Mutex([0]))\n    var t = spawn work(m.clone())\n    var c: Channel[int] = Channel(0)\n    var p = spawn ping(c)\n    var g2 = ok.lock()\n    g2.append(2)\n    print(\"a normal lock\", g2.get())\n    c.recv()\n    while true:\n        var g = m.lock()\n        print(\"still clean\", len(g.get()))\n").unwrap();
    for args in [&["run", "poison.pat"][..], &["run", "--interp", "poison.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok, "{:?}", args);
        assert_eq!(out.lines().next(), Some("a normal lock [0, 2]"), "{:?}", args);
        assert!(err.ends_with("panic: PoisonError: a task panicked while holding the lock\n"), "{:?}: {}", args, err);
    }
    let read = "\"\"\"R.\"\"\"\nfrom std.sync import Arc, RwLock\n\ndef reader(r: Arc[RwLock[int]]) -> int:\n    \"\"\"Read, then fail.\n\n    r: the value.\n    returns: never.\n    \"\"\"\n    var g = r.read()\n    var xs: list[int] = []\n    return xs[g.get()]\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var r = Arc(RwLock(3))\n    (spawn reader(r.clone())).detach()\n    var w = r.write()\n    w.set(4)\n    print(\"written\", w.get())\n";
    std::fs::write(dir.join("read.pat"), read).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "--interp", "read.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, "written 4\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `pat run --link <lib>` loads a shared library for the program's
/// `extern "C"` functions, in the JIT and the interpreter; without it,
/// the missing symbol is named with the remedy.
#[test]
fn run_links_a_shared_library() {
    let dir = std::env::temp_dir().join(format!("pat_cli_link_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("geo.c"), "long long pat_test_triple(long long x) { return 3 * x; }\n").unwrap();
    let lib = &shared_library("geo");
    let cc = Command::new(patc::codegen::host_cc()).args(["-shared", "-fPIC", "-o", lib, "geo.c"]).current_dir(&dir).status();
    if !cc.map(|s| s.success()).unwrap_or(false) {
        eprintln!("no C compiler: skipped");
        return;
    }
    std::fs::write(
        dir.join("l.pat"),
        "\"\"\"Link.\"\"\"\n\nextern \"C\":\n    fn pat_test_triple(x: int) -> int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        print(pat_test_triple(14))\n",
    )
    .unwrap();
    for args in [&["run", "--link", "geo", "l.pat"][..], &["run", "--interp", "--link", "geo", "l.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, "42\n", "{:?}", args);
    }
    let (ok, _, err) = pat(&dir, &["run", "l.pat"]);
    assert!(!ok);
    assert!(err.contains("extern function `pat_test_triple` not found (load its library with `pat run --link <lib>`)"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every scalar type and a pointer through `extern "C"` and through an
/// exported function, the limits of each: the same in every mode; and from
/// C, with garbage in a register above a narrow argument.
#[test]
fn values_cross_the_c_boundary_whole() {
    let dir = std::env::temp_dir().join(format!("pat_cli_ffi_values_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ffi");
    for f in ["values.pat", "callee.c", "caller.c"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let lib = &shared_library("callee");
    let ok = |c: &mut Command| {
        let o = c.current_dir(&dir).output().unwrap();
        assert!(o.status.success(), "{:?}: {}{}", c, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        lines_of(&o.stdout)
    };
    let shared = dir.join(lib);
    // (a DLL is found by its name, beside the program)
    let named = format!("-Wl,{},{}", if cfg!(target_os = "macos") { "-install_name" } else { "-soname" }, shared.display());
    ok(Command::new(patc::codegen::host_cc()).args(["-shared", "-fPIC", "-O1", "-o"]).arg(&shared).args((!cfg!(windows)).then_some(named)).arg("callee.c"));
    let (done, want, err) = pat(&dir, &["run", "--interp", "--link", "callee", "values.pat"]);
    assert!(done, "{}", err);
    assert!(want.contains("18446744073709551615 18446744073709551615\n") && want.ends_with("255 256\n"), "{}", want);
    let (done, out, err) = pat(&dir, &["run", "--link", "callee", "values.pat"]);
    assert!(done && out == want, "{}{}", out, err);
    for release in [&[][..], &["--release"]] {
        ok(Command::new(env!("CARGO_BIN_EXE_patc")).args(["values.pat", "-o", "values", "--link", "callee"]).args(release).env("LIBRARY_PATH", &dir));
        assert_eq!(ok(Command::new(dir.join("values")).env("LD_LIBRARY_PATH", &dir)), want, "{:?}", release);
        ok(Command::new(env!("CARGO_BIN_EXE_patc")).args(["values.pat", "--lib", "-o", "libvalues.a"]).args(release));
        ok(Command::new(patc::codegen::host_cc()).args(["-O2", "-w", "-o", "caller", "caller.c", "callee.c", "libvalues.a"]).args(RUNTIME_LIBS));
        assert_eq!(ok(&mut Command::new(dir.join("caller"))), "good\n", "{:?}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// C integer widths at the FFI boundary: narrowed going out, sign- or
/// zero-extended coming back, the same in the JIT, the interpreter and
/// both compiled backends.
#[test]
fn c_integer_widths_cross_the_boundary() {
    let dir = std::env::temp_dir().join(format!("pat_cli_widths_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("w.c"),
        "#include <stdint.h>\nint32_t w_neg32(int32_t x) { return -x; }\nuint8_t w_inc8(uint8_t x) { return (uint8_t)(x + 1); }\nint16_t w_twice16(int16_t x) { return (int16_t)(x * 2); }\nuint32_t w_big(void) { return 4000000000u; }\nfloat w_half(float x) { return x / 2.0f; }\nuint64_t w_top(uint64_t x) { return x | 0x8000000000000000ull; }\n",
    )
    .unwrap();
    let lib = &shared_library("w");
    let cc = Command::new(patc::codegen::host_cc()).args(["-shared", "-fPIC", "-o", lib, "w.c"]).current_dir(&dir).status();
    if !cc.map(|s| s.success()).unwrap_or(false) {
        eprintln!("no C compiler: skipped");
        return;
    }
    std::fs::write(
        dir.join("w.pat"),
        "\"\"\"Widths.\"\"\"\n\nextern \"C\":\n    fn w_neg32(x: int32) -> int32\n    fn w_inc8(x: uint8) -> uint8\n    fn w_twice16(x: int16) -> int16\n    fn w_big() -> uint32\n    fn w_half(x: float32) -> float32\n    fn w_top(x: uint64) -> uint64\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        print(w_neg32(5), w_neg32(-7), w_inc8(255), w_inc8(41), w_twice16(20000), w_big())\n        print(w_half(0.2), w_top(1), type(w_big()))\n",
    )
    .unwrap();
    let want = "-5 7 0 42 -25536 4000000000\n0.1 9223372036854775809 uint32\n";
    for args in [&["run", "--link", "w", "w.pat"][..], &["run", "--interp", "--link", "w", "w.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["w.pat", "--link", "w", "-o", "wbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("wbin")).current_dir(&dir).env("DYLD_LIBRARY_PATH", &dir).env("LD_LIBRARY_PATH", &dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A package's `[native]` Rust crate: built with cargo, loaded by
/// `pat run` (JIT and interpreter), linked by `patc`, for a program of a
/// project depending on the package.
#[test]
#[cfg_attr(windows, ignore = "a package's Rust crate: not supported on Windows yet")]
fn a_package_native_library() {
    let dir = std::env::temp_dir().join(format!("pat_cli_native_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["geo/src", "geo/native/src", "app"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("geo/pat.toml"), "[package]\nname = \"geo\"\nentry = \"src/area.pat\"\n\n[native]\ncrate = \"native\"\nlib = \"geo_native\"\n").unwrap();
    std::fs::write(dir.join("geo/native/Cargo.toml"), "[package]\nname = \"geo-native\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nname = \"geo_native\"\ncrate-type = [\"staticlib\", \"cdylib\"]\n\n[workspace]\n").unwrap();
    std::fs::write(dir.join("geo/native/src/lib.rs"), "#[no_mangle]\npub extern \"C\" fn geo_area(w: i64, h: i64) -> i64 {\n    w * h\n}\n").unwrap();
    std::fs::write(dir.join("geo/src/area.pat"), "\"\"\"Areas.\"\"\"\n\nextern \"C\":\n    fn geo_area(w: int, h: int) -> int\n\ndef area(w: int, h: int) -> int:\n    \"\"\"A rectangle's area.\n\n    w: its width.\n    h: its height.\n    returns: w * h.\n    \"\"\"\n    unsafe:\n        return geo_area(w, h)\n").unwrap();
    std::fs::write(dir.join("app/pat.toml"), "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"../geo/src\" }\n").unwrap();
    std::fs::write(dir.join("app/main.pat"), "\"\"\"App.\"\"\"\n\nfrom geo.area import area\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(area(6, 7))\n").unwrap();
    let app = dir.join("app");
    for args in [&["run", "main.pat"][..], &["run", "--interp", "main.pat"][..]] {
        let (ok, out, err) = pat(&app, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, "42\n", "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", "appbin"]).current_dir(&app).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(app.join("appbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A package's `[native]` C files (no crate): compiled by pat into a
/// static library (`patc`) and a shared one (`pat run`, JIT and
/// interpreter); a changed header compiles its users again.
#[test]
fn a_package_native_c_library() {
    let dir = std::env::temp_dir().join(format!("pat_cli_native_c_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["geo/src", "geo/c/include", "app"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("geo/pat.toml"), "[package]\nname = \"geo\"\nentry = \"src/area.pat\"\n\n[native]\nlib = \"geo\"\nc = [\"c/*.c\"]\ninclude = [\"c/include\"]\ncflags = \"-DSCALE=1\"\n").unwrap();
    std::fs::write(dir.join("geo/c/include/geo.h"), "#define FACTOR 1\nlong long geo_twice(long long x);\n").unwrap();
    std::fs::write(dir.join("geo/c/area.c"), "#include <geo.h>\nlong long geo_area(long long w, long long h) { return geo_twice(w * h) / 2 * FACTOR * SCALE; }\n").unwrap();
    std::fs::write(dir.join("geo/c/twice.c"), "#include <geo.h>\nlong long geo_twice(long long x) { return 2 * x; }\n").unwrap();
    std::fs::write(dir.join("geo/src/area.pat"), "\"\"\"Areas.\"\"\"\n\nextern \"C\":\n    fn geo_area(w: int, h: int) -> int\n\ndef area(w: int, h: int) -> int:\n    \"\"\"A rectangle's area.\n\n    w: its width.\n    h: its height.\n    returns: w * h.\n    \"\"\"\n    unsafe:\n        return geo_area(w, h)\n").unwrap();
    std::fs::write(dir.join("app/pat.toml"), "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"../geo/src\" }\n").unwrap();
    std::fs::write(dir.join("app/main.pat"), "\"\"\"App.\"\"\"\n\nfrom geo.area import area\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(area(6, 7))\n").unwrap();
    let app = dir.join("app");
    for args in [&["run", "main.pat"][..], &["run", "--interp", "main.pat"][..]] {
        let (ok, out, err) = pat(&app, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, "42\n", "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", "appbin"]).current_dir(&app).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(app.join("appbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    // the header changes: area.c is compiled again (twice.c too: it
    // includes it), the program sees the new factor
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(dir.join("geo/c/include/geo.h"), "#define FACTOR 3\nlong long geo_twice(long long x);\n").unwrap();
    let (ok, out, err) = pat(&app, &["run", "main.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, "126\n");
    assert!(dir.join("geo/target/native-c/host/libgeo_c.a").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tuples compared, sorted (a tuple key), as dict keys and set elements,
/// in every mode.
#[test]
fn tuples_ordered_and_hashed_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_tuples_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), TUPLES).unwrap();
    let want = "false false [(1, a), (1, b)]\n[(3, x), (1, y), (1, z)]\nSome(6) 2 true\n1 (1, 3) true\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("tbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `with` block's body assigns the enclosing function's variables
/// (`x = e` on a `var x` bound before the block), in every mode.
#[test]
fn with_body_assigns_enclosing_variables() {
    let dir = std::env::temp_dir().join(format!("pat_cli_with_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.pat"), WITH_ASSIGN).unwrap();
    let want = "2 3 inner\ndropped\n7\n";
    for args in [&["run", "w.pat"][..], &["run", "--interp", "w.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "wbin"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("wbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    let _ = std::fs::remove_dir_all(&dir);
}

const WITH_ASSIGN: &str = r#""""w"""

class G:
    """A guard.

    n: a number.
    """
    n: int

    def drop(own self):
        """Say so."""
        if self.n == 1:
            print("dropped")

def main():
    """R."""
    var x = 1
    var y = 1
    var s = "outer"
    with g = G(1):
        x = 2
        y = y + g.n + 1
        s = "inner"
        var z = 9
        print(x, y, s)
    var k = 5
    for i in range(2):
        with h = G(0):
            k = k + 1
    print(k)
"#;

const TUPLES: &str = r#""""t"""

def main():
    """R."""
    var a = (1, "b")
    var b = (1, "a")
    print(a < b, a == b, sorted([a, b]))
    var xs = [(3, "x"), (1, "z"), (1, "y")]
    print(sorted(xs, key = lambda p: (-p[0], p[1])))
    var d: dict[(int, str), int] = {}
    d.set((1, "a"), 5)
    d.set((1, "a"), d.get((1, "a")).unwrap() + 1)
    d.set((2, "b"), 7)
    print(d.get((1, "a")), len(d), (1, "a") in d)
    var s: set[(int, int)] = set()
    s.add((1, 2))
    s.add((1, 2))
    print(len(s), max([(1, 2), (1, 3), (0, 9)]), (1.5, 2) < (1.5, 3))
"#;

/// Format specs (`{x:.2f}`, `format(x, spec)`) in every mode, as Python
/// prints them; a spec that does not apply panics with the same message.
#[test]
fn format_specs_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_format_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), FORMATS).unwrap();
    std::fs::write(dir.join("e.pat"), "\"\"\"E.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(format(1.5, \"d\"))\n").unwrap();
    let want = "3.14|2.250|1,234,567|   1,234,567|-00042|0xff|0b11111111\n0.12|1.235e+04|0.000123|1.23457e+08|2.0|25.6%\n   abc|abc|--ab--|true|  true|7.00|0,001,234|f_ffff\n18,446,744,073,709,551,615|0.100|    3.1416|3.14      |   3.1    |-0.0\n3.141590e+00 1_234_567 **é**   [1, 2]\n1\n";
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for args in [&["run", "e.pat"][..], &["run", "--interp", "e.pat"][..]] {
        let (ok, _, err) = pat(&dir, args);
        assert!(!ok && err.contains("ValueError: Unknown format code 'd' for a float"), "{:?}: {}", args, err);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("fbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    let _ = std::fs::remove_dir_all(&dir);
}

const FORMATS: &str = r#""""Format specs."""

def main():
    """Run."""
    var x = 3.14159
    var c = [[1.5, 2.25]]
    var n = 1234567
    var u: uint64 = uint64(18446744073709551615)
    var f32v: float32 = float32(0.1)
    print(f"{x:.2f}|{c[0][1]:.3f}|{n:,}|{n:>12,}|{-42:+06}|{255:#x}|{255:#010b}")
    print(f"{0.125:.2f}|{12345.678:.3e}|{0.0001234:.3g}|{123456789.0:g}|{2.0:.3}|{0.256:.1%}")
    print(f"{'abc':>6}|{'abcdef':.3}|{'ab':-^6}|{true}|{true:>6}|{7:.2f}|{1234:09,}|{1048575:_x}")
    print(f"{u:,}|{f32v:.3f}|{x:10.4f}|{x:<10.2f}|{x:^10.1f}|{-0.0:.1f}")
    print(format(x, "e"), format(n, "_"), format("é", "*^5"), format([1, 2], ">8"))
    var d = {"a:b": 1}
    print(f"{d['a:b']}")
"#;

/// The fixes the reviewability study asked for, in every mode:
/// `st.append(st[i])` and `d.set(k, d.get(k)... + 1)`,
/// `Result.unwrap_or`, and `exit(code)` from a nested function (the
/// output written before it flushed; the status the program's).
#[test]
fn study_fixes_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fixes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), FIXES).unwrap();
    let want = "[3, 3] 2 5 line\n7 -1\nbye\n";
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}", args);
        assert_eq!(st.status.code(), Some(3), "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("fbin")).stdout(std::process::Stdio::piped()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    assert_eq!(run.status.code(), Some(3));
    // `main`'s int result is the status in every mode
    std::fs::write(dir.join("m.pat"), "\"\"\"M.\"\"\"\n\ndef main() -> int:\n    \"\"\"Run.\n\n    returns: 4.\n    \"\"\"\n    return 4\n").unwrap();
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(st.status.code(), Some(4), "{:?}", args);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The fixes the guide asked for, in every mode: `main() -> int throws E`
/// exits with its int, a try-expression as a call's argument is its
/// value, a list's method returning none used as a value (none, the
/// list changed); a static method called on an instance and a str
/// method missing an argument (`s.split()`) are compile errors.
#[test]
fn guide_fixes_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_guide_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("g.pat"), GUIDE).unwrap();
    let want = "2 0\n3 ok2 no\n9 7\nnone none [1, 2, 4, 0]\n";
    for args in [&["run", "g.pat"][..], &["run", "--interp", "g.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert_eq!(st.status.code(), Some(5), "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["g.pat", "-o", "gbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("gbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
        assert_eq!(run.status.code(), Some(5), "{:?}", rel);
    }
    let rejected = [
        ("s.pat", "class A:\n    \"\"\"A.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    @staticmethod\n    def make() -> int:\n        \"\"\"Make.\n\n        returns: 3.\n        \"\"\"\n        return 3\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(A(1).make())\n", "`make` is a static method of `A`: call it on the type, `A.make(...)`"),
        ("w.pat", "def main():\n    \"\"\"Run.\"\"\"\n    print(\"  a  b \".split())\n", "missing argument: `split` expects 1, got 0"),
    ];
    for (file, src, msg) in rejected {
        std::fs::write(dir.join(file), format!("\"\"\"R.\"\"\"\n\n{}", src)).unwrap();
        for args in [&["run", file][..], &["run", "--interp", file][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", "rbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Slices take Python's bounds in every mode: a negative bound counts
/// from the end, each is clamped to the length, the slice is empty when
/// the first is not before the last (lists, str, `slice`, `byte_slice`,
/// ndarray views and slice assignment).
#[test]
fn negative_slice_bounds_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_slices_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.pat"), SLICES).unwrap();
    let want = "[3, 4] [0, 1, 2, 3] [2, 3] [0, 1] [] [] [0, 1, 2, 3, 4]\nllo héll l hé  él llo\n[4] héll lo ab\n[3, 4] [0, 1] []\n[[5, 6]]\n[0, 0, 7, 8]\n";
    for args in [&["run", "s.pat"][..], &["run", "--interp", "s.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["s.pat", "-o", "sbin"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("sbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    let _ = std::fs::remove_dir_all(&dir);
}

const MATCH_EXPR_VARIANTS: &str = r#""""A match expression matches unit variants by their bare names."""

enum Msg:
    """Actions.

    Increment: one up.
    Decrement: one down.
    Reset: back to zero.
    """
    Increment
    Decrement
    Reset

def step(msg: Msg) -> int:
    """The step of an action.

    msg: the action.
    returns: its step.
    """
    return match msg:
        case Increment: 1
        case Decrement: -1
        case Reset: 0

def name_of(pair: tuple[Msg, int]) -> str:
    """A pair's label.

    pair: an action and a count.
    returns: the label.
    """
    var label = match pair:
        case (Decrement, n) if n > 1: f"down {n}"
        case (Decrement, _): "down"
        case _: "other"
    return label

def main():
    """Run."""
    print(step(Increment), step(Decrement), step(Reset))
    var up = match Decrement:
        case Increment: "up"
        case _: "not up"
    print(f"{up}")
    print(name_of((Decrement, 3)), name_of((Decrement, 1)), name_of((Increment, 3)))
    print([Increment, Reset, Decrement].map(lambda m: step(m)))
"#;

/// A bare name in a match expression's arm is the unit variant of that
/// name when one is in reach, as in a match statement, wherever the
/// expression sits (a return, a binding, a guarded tuple pattern, a
/// lambda's call),
/// in every mode.
#[test]
fn match_expression_unit_variants_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_matchexpr_variants_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.pat"), MATCH_EXPR_VARIANTS).unwrap();
    let want = "1 -1 0\nnot up\ndown 3 down other\n[1, 0, -1]\n";
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, extra) in [("mbin", None), ("mrel", Some("--release"))] {
        let mut args = vec!["m.pat", "-o", bin];
        args.extend(extra);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `patc --check` sees the runtime library's pat definitions (`sorted`
/// and the like) as `pat check` and the builds do, and still reports a
/// real error.
#[test]
fn patc_check_sees_the_runtime_library() {
    let dir = std::env::temp_dir().join(format!("pat_cli_patc_check_lib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ok.pat"), "\"\"\"Sorted.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(sorted([3, 1, 2]), sorted([\"b\", \"a\"], reverse = true))\n").unwrap();
    std::fs::write(dir.join("bad.pat"), "\"\"\"Bad.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var x: int = sorted([1])\n").unwrap();
    let patc = |f: &str| Command::new(env!("CARGO_BIN_EXE_patc")).args([f, "--check"]).current_dir(&dir).output().unwrap();
    let ok = patc("ok.pat");
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let bad = patc("bad.pat");
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("bad.pat:5:"), "{}", String::from_utf8_lossy(&bad.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `m.f` names module m's `f` even where a local binding is also named
/// `f`: a variable, a parameter or a loop variable, inside a lambda too.
#[test]
fn module_qualified_names_are_not_captured_by_locals() {
    let dir = std::env::temp_dir().join(format!("pat_cli_mod_shadow_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc = |w: &str| format!("\"\"\"{}.\n\n    a: a.\n    returns: it.\n    \"\"\"\n", w);
    std::fs::write(
        dir.join("scoring.pat"),
        format!("\"\"\"S.\"\"\"\n\ndef score(a: int) -> int:\n    {}    return a * 2\n\nvar step = 5\n", doc("Double")),
    )
    .unwrap();
    std::fs::write(
        dir.join("dp.pat"),
        format!(
            "\"\"\"D.\"\"\"\nimport scoring\nimport scoring as sc\n\ndef back(a: int) -> int:\n    {}    var score = 1\n    score += scoring.score(a)\n    for step in range(2):\n        score += sc.step + step\n    return again(score)\n\ndef again(score: int) -> int:\n    {}    var f = lambda a: sc.score(score) + a\n    return f(score)\n",
            doc("Back"),
            doc("Again")
        ),
    )
    .unwrap();
    std::fs::write(dir.join("main.pat"), "\"\"\"M.\"\"\"\nimport dp\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(dp.back(3))\n").unwrap();
    // score = 1 + 6 + (5 + 0) + (5 + 1) = 18; again(18) = 36 + 18
    let want = "54\n";
    for args in [&["run", "main.pat"][..], &["run", "--interp", "main.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, extra) in [("mbin", None), ("mrel", Some("--release"))] {
        let mut args = vec!["main.pat", "-o", bin];
        args.extend(extra);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A type alias is importable: `from m import A` and `m.A` name the
/// alias's type in another module, its names resolved in the alias's
/// module (the entry's own `Box` does not capture reactive's), in every
/// mode.
#[test]
fn type_aliases_are_imported() {
    let dir = std::env::temp_dir().join(format!("pat_cli_alias_import_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("reactive.pat"), ALIAS_REACTIVE).unwrap();
    std::fs::write(dir.join("main.pat"), ALIAS_MAIN).unwrap();
    let want = "2 2 2 own\n";
    for args in [&["run", "main.pat"][..], &["run", "--interp", "main.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, extra) in [("abin", None), ("arel", Some("--release"))] {
        let mut args = vec!["main.pat", "-o", bin];
        args.extend(extra);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const ALIAS_REACTIVE: &str = r#""""R."""

@clone
class Box[V]:
    """B.

    items: items.
    """
    items: list[V]

    def size(self) -> int:
        """Size.

        returns: it.
        """
        return len(self.items)

@clone
class Num:
    """N.

    v: v.
    """
    v: int

type Nums = Box[Num]
type Many = list[Nums]
"#;

const ALIAS_MAIN: &str = r#""""M."""
from reactive import Nums, Num, Box as B
import reactive as r

class Box:
    """The entry's own Box.

    w: w.
    """
    w: str

class Holder:
    """H.

    n: n.
    """
    n: Nums

def count(b: Nums) -> int:
    """C.

    b: b.
    returns: it.
    """
    return b.size()

def make() -> r.Nums:
    """Mk.

    returns: it.
    """
    return B([Num(1), Num(2)])

def main():
    """Run."""
    var n: Nums = make()
    var all: r.Many = [n.clone(), make()]
    var h = Holder(make())
    print(count(n), len(all), h.n.size(), Box("own").w)
"#;

/// A tuple written as a match subject reads its elements in place:
/// borrowed parameters and owned locals need no copy and stay usable,
/// a moved element is taken, and every value is freed once, in every
/// mode.
#[test]
fn a_tuple_subject_reads_borrowed_values() {
    let dir = std::env::temp_dir().join(format!("pat_cli_tuple_subject_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), TUPLE_SUBJECT).unwrap();
    let want = "false true\nfree 5\n6\n1 2\npair 7 8\nc still 7\nmoved 9 3\nend\nfree 9\nfree 8\nfree 7\nfree 2\nfree 1\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, extra) in [("tbin", None), ("trel", Some("--release"))] {
        let mut args = vec!["t.pat", "-o", bin];
        args.extend(extra);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const TUPLE_SUBJECT: &str = r#""""T."""

class Buf:
    """A word.

    p: memory.
    """
    p: ptr[int]

    def drop(own self):
        """Free."""
        print("free", self.get())
        unsafe:
            self.p.free()

    def get(self) -> int:
        """Word.

        returns: it.
        """
        unsafe:
            return self.p[0]

def make(v: int) -> Buf:
    """Make.

    v: v.
    returns: it.
    """
    unsafe:
        var q: ptr[int] = alloc(1)
        q[0] = v
        return Buf(q)

def same(a: Buf, b: Buf) -> bool:
    """Same.

    a: a.
    b: b.
    returns: it.
    """
    match (a, b):
        case (x, y):
            return x.get() == y.get()

def total(a: Buf) -> int:
    """Mixed.

    a: a.
    returns: it.
    """
    return match (a, make(5)):
        case (x, y): x.get() + y.get()

def main():
    """M."""
    var a = make(1)
    var b = make(2)
    print(same(a, b), same(a, a))
    print(total(a))
    print(a.get(), b.get())
    var c = make(7)
    match (c, make(8)):
        case (x, y):
            print("pair", x.get(), y.get())
    print("c still", c.get())
    var d = make(9)
    match (move d, 3):
        case (x, n):
            print("moved", x.get(), n)
    print("end")
"#;

/// An import from std names a std module and, in `from std.X import n`,
/// a name pat defines: anything else is an error at the import line in
/// every mode, before the program runs.
#[test]
fn unknown_std_imports_are_errors() {
    let dir = std::env::temp_dir().join(format!("pat_cli_std_imports_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        ("name.pat", "from std.process import turlututu", "name.pat:3:1: error: `std.process` has no name `turlututu`"),
        ("module.pat", "import std.nosuchmod", "module.pat:3:1: error: no std module `std.nosuchmod`"),
        ("frommod.pat", "from std.sys import argv", "frommod.pat:3:1: error: no std module `std.sys`"),
        ("wrongmod.pat", "from std.process import argv", "wrongmod.pat:3:1: error: `std.process` has no name `argv`\n  help: it is in std.args"),
        ("wrongfs.pat", "from std.process import read_file", "wrongfs.pat:3:1: error: `std.process` has no name `read_file`\n  help: it is in std.fs"),
        ("builtin.pat", "from std.process import len", "builtin.pat:3:1: error: `std.process` has no name `len`\n  help: `len` is a builtin: use it without an import"),
        ("internal.pat", "from std.process import __random_bits", "internal.pat:3:1: error: `std.process` has no name `__random_bits`"),
    ];
    for (f, import, want) in cases {
        std::fs::write(dir.join(f), format!("\"\"\"I.\"\"\"\n\n{}\n\nprint(\"ran\")\n", import)).unwrap();
        for args in [&["run", f][..], &["run", "--interp", f][..]] {
            let (ok, out, err) = pat(&dir, args);
            assert!(!ok && !out.contains("ran") && err.contains(want), "{:?}: {}", args, err);
        }
        let c = Command::new(env!("CARGO_BIN_EXE_patc")).args([f, "--check"]).current_dir(&dir).output().unwrap();
        assert!(!c.status.success() && String::from_utf8_lossy(&c.stderr).contains(want), "{}", String::from_utf8_lossy(&c.stderr));
    }
    std::fs::write(
        dir.join("ok.pat"),
        "\"\"\"I.\"\"\"\n\nfrom std.args import argv\nfrom std.task import Channel, par_map\nfrom std.math import sqrt, pi\nfrom std.sync import Mutex, Arc\nfrom std.json import json_dumps as js, JsonInt\nfrom std.str import rust_display\nfrom std.option import Option\nimport std.math\n\nprint(len(argv()), js(JsonInt(1)), rust_display(0.5))\n",
    )
    .unwrap();
    for args in [&["run", "ok.pat"][..], &["run", "--interp", "ok.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok && out == "0 1 0.5\n", "{:?}: {}{}", args, out, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A simd shift whose count is outside the lane's width, an integer
/// lane divided by zero or the least value divided by -1 panic as the
/// scalars do, at the first lane that fails, in every mode: the
/// interpreter, the JIT, Cranelift and LLVM.
#[test]
fn simd_panics_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_simd_panics_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        ("var a: simd[uint32, 4] = simd(uint32(1))\n    var k: uint32 = 32\n    print(a << k)", "shift overflow"),
        ("var a: simd[int8, 16] = simd(int8(1))\n    var k: simd[int8, 16] = simd(int8(3))\n    k = k - k.shift_lanes(15) * int8(4)\n    print(a >> k)", "shift overflow"),
        ("var a: simd[int, 2] = simd([-9223372036854775807 - 1, 7])\n    var m: simd[int, 2] = simd([-1, 0])\n    print(a / m)", "integer overflow"),
        ("var a: simd[int, 2] = simd([-9223372036854775807 - 1, 7])\n    var m: simd[int, 2] = simd([0, -1])\n    print(a / m)", "division by zero"),
        ("var a: simd[int32, 4] = simd([-2147483647 - 1, 7, 9, -9])\n    print(a / int32(-1))", "integer overflow"),
        ("var a: simd[uint16, 8] = simd(uint16(65535))\n    var z: uint16 = 0\n    print(a / z)", "division by zero"),
    ];
    for (i, (body, msg)) in cases.iter().enumerate() {
        let f = format!("p{}.pat", i);
        std::fs::write(dir.join(&f), format!("\"\"\"P.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    {}\n", body)).unwrap();
        let want = format!("panic: RuntimeError: {}", msg);
        for args in [&["run", f.as_str()][..], &["run", "--interp", f.as_str()][..]] {
            let (ok, _, err) = pat(&dir, args);
            assert!(!ok && err.contains(&want), "{:?}: {}", args, err);
        }
        for release in [false, true] {
            let exe = format!("p{}{}", i, if release { "r" } else { "d" });
            let mut args = vec![f.as_str(), "-o", exe.as_str()];
            if release {
                args.push("--release");
            }
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(&exe)).output().unwrap();
            let err = String::from_utf8_lossy(&run.stderr);
            assert!(!run.status.success() && err.contains(&want), "{} {}: {}", f, exe, err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SLICES: &str = r#""""Slices."""

def main():
    """Run."""
    var xs = [0, 1, 2, 3, 4]
    var s = "héllo"
    print(xs[-2:], xs[:-1], xs[-3:-1], xs[-10:2], xs[3:1], xs[1:-10], xs[:])
    print(s[-3:], s[:-1], s[-2:-1], s[-10:2], s[3:1], s.slice(-4, -2), s[2:])
    var i = -1
    print(xs[i:], s[:i], "hello".byte_slice(-2, 99), "abc".byte_slice(-9, -1))
    var a = ndarray([0, 1, 2, 3, 4])
    print(a[-2:], a[:-3], a[3:1])
    var m = ndarray([[1, 2, 3], [4, 5, 6]])
    print(m[-1:, -2:])
    var b = ndarray([0, 0, 0, 0])
    b[-2:] = ndarray([7, 8])
    print(b)
"#;

/// A list repeated by an int (`xs * n`, `n * xs`, `xs *= n`) is Python's
/// list of the elements n times, none when n <= 0, in every mode; each
/// element is a copy (a `Clone` element cloned: the rows of `[[0] * 3] *
/// 2` are two lists), in a generic function too; a string's repetition
/// alongside.
#[test]
fn list_repetition_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_repeat_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("r.pat"), REPEAT).unwrap();
    let want = "[-1, -1, -1] [1.5, 2.5, 1.5, 2.5] [a, b, a, b] [] []\n[[0, 7, 0], [0, 0, 0]] 2 1\n[] [(1, x), (1, x)] [1, 2, 1, 2]\n[1, 2, 3] [1, 2, 1, 2] [x, x, x] [[1], [1]] ababab cc\n";
    for args in [&["run", "r.pat"][..], &["run", "--interp", "r.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["r.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const REPEAT: &str = r#""""List repetition."""

@clone
class Q:
    """A cloneable box.

    xs: the items.
    """
    xs: list[int]

def rep[T: Clone](xs: list[T], n: int) -> list[T]:
    """Repeat.

    xs: the list.
    n: the count.
    returns: the list n times.
    """
    return xs * n

def main():
    """Print repetitions."""
    print([-1] * 3, 2 * [1.5, 2.5], ["a", "b"] * 2, [true] * 0, [1] * -2)
    var grid = [[0] * 3] * 2
    grid[0][1] = 7
    var qs = [Q([1])] * 2
    qs[0].xs.append(5)
    print(grid, len(qs[0].xs), len(qs[1].xs))
    var n = 3
    var zs: list[int] = []
    var xs = [1, 2]
    xs *= 2
    print(zs * n, [(1, "x")] * 2, xs)
    var a = [1, 2]
    var b = a * 2
    a.append(3)
    print(a, b, rep(["x"], 3), rep([[1]], 2), "ab" * 3, 2 * "c")
"#;

/// A parameter without `var` is immutable; copied into a local
/// of another name (`var n2 = n`, `var xs2 = xs.clone()`), the body rebinds
/// and changes it and the caller's value is left as it was, in a method, a
/// loop, a try body and its handler, a generator, an async function, a
/// task; an `own` parameter's old value is dropped. Rebinding or mutating
/// the parameter itself is an error in every mode
/// (immutable_binding_error_names_the_fix).
#[test]
fn parameters_copied_into_locals_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_rebind_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("r.pat"), REBIND).unwrap();
    let want = "3 a! a [1, 2, 9] [1, 2] 7 7 other a abab\na! a~ a\nx+ 20\ns012 2 -1 q?!\n4 dflt v 8 10\n[d:3, d:2, d:1]\nw...\nt/7=49\n[p/1=1, p/2=4, p/3=9]\n";
    for args in [&["run", "r.pat"][..], &["run", "--interp", "r.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["r.pat", "-o", "rbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("rbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const REBIND: &str = r#""""Parameters copied into locals of another name (`var n2 = n`), which the
body rebinds and changes; the caller's values are left as they were."""

class P:
    """A point.

    x: abscissa.
    """
    x: int

def inc(n: int) -> int:
    """Doc.

    n: a number.
    returns: n + 1.
    """
    var n2 = n
    n2 = n2 + 1
    n2 += 1
    return n2

def bang(s: str) -> str:
    """Doc.

    s: a string.
    returns: s with a bang.
    """
    var s2 = s
    s2 = s2 + "!"
    return s2

def tilde(s: str) -> str:
    """Doc.

    s: a string.
    returns: s with a tilde.
    """
    var s2 = s
    s2 += "~"
    return s2

def grow(xs: list[int]) -> list[int]:
    """Doc.

    xs: a list.
    returns: a longer copy.
    """
    var xs2 = xs.clone()
    xs2 = xs2.clone()
    xs2.append(9)
    return xs2

def shift(p: P) -> int:
    """Doc.

    p: a point.
    returns: its new x.
    """
    var p2 = P(p.x)
    p2 = P(p2.x + 5)
    p2.x += 1
    return p2.x

def count(n: int) -> int:
    """Doc.

    n: a start.
    returns: steps.
    """
    var n2 = n
    var k = 0
    while n2 > 0:
        n2 = n2 // 2
        k += 1
    return k

def pick(s: str, c: bool) -> str:
    """Doc.

    s: a string.
    c: whether to replace it.
    returns: s or another.
    """
    var s2 = s
    if c:
        s2 = "other"
    return s2

def own_it(s: own str) -> str:
    """Doc.

    s: a string.
    returns: it doubled.
    """
    var s2 = s
    s2 = s2 + s2
    return s2

class Acc:
    """An accumulator.

    total: the sum.
    """
    total: int

    def add(var self, n: int, s: str) -> str:
        """Doc.

        n: a number.
        s: a label.
        returns: the label.
        """
        var n2 = n
        var s2 = s
        n2 = n2 * 10
        s2 = s2 + "+"
        self.total += n2
        return s2

def loop_str(s: str, k: int) -> str:
    """Doc.

    s: a string.
    k: times.
    returns: s grown.
    """
    var s2 = s
    for i in range(k):
        s2 = s2 + str(i)
    return s2

def check(s: str) -> int throws ValueError:
    """Doc.

    s: text.
    returns: its length.
    raises: ValueError if it is not "12".
    """
    if s != "12":
        raise ValueError("not 12: " + s)
    return len(s)

def parse(s: str) -> int:
    """Doc.

    s: text.
    returns: its value, or -1.
    """
    var s2 = s
    try:
        s2 = s2.trim()
        return check(s2)
    except ValueError:
        s2 = "bad"
        return -1

def captured(s: str) -> str:
    """Doc.

    s: text.
    returns: from a closure.
    """
    var s2 = s
    s2 = s2 + "?"
    f = lambda: s2 + "!"
    return f()

def drop_own(xs: own list[str]) -> int:
    """Doc.

    xs: strings.
    returns: a size.
    """
    var xs2 = xs
    xs2 = ["a", "b", "c"]
    xs2.append("d")
    return len(xs2)

def opt(o: Option[str]) -> str:
    """Doc.

    o: maybe a string.
    returns: it or a default.
    """
    var o2 = o.clone()
    if o2 == None:
        o2 = Some("dflt")
    match o2:
        case Some(v):
            return v
        case None:
            return ""

def deflt(n: int = 4) -> int:
    """Doc.

    n: a number.
    returns: twice.
    """
    var n2 = n
    n2 *= 2
    return n2

def down(n: int, tag: str) -> Iterator[str]:
    """Doc.

    n: a start.
    tag: a prefix.
    returns: labels.
    """
    var n2 = n
    var tag2 = tag
    tag2 = tag2 + ":"
    while n2 > 0:
        yield tag2 + str(n2)
        n2 -= 1

async def later(s: str, k: int) -> str:
    """Doc.

    s: text.
    k: times.
    returns: s repeated.
    """
    var s2 = s
    await sleep(0.001)
    for i in range(k):
        s2 = s2 + "."
    return s2

def work(n: int, s: str) -> str:
    """Doc.

    n: a number.
    s: text.
    returns: both.
    """
    var n2 = n
    var s2 = s
    s2 = s2 + "/" + str(n2)
    n2 = n2 * n2
    return s2 + "=" + str(n2)

def main():
    """Main."""
    var xs = [1, 2]
    s = "a"
    print(inc(1), bang(s), s, grow(xs), xs, shift(P(1)), count(100), pick(s, true), pick(s, false), own_it("ab"))
    f = lambda: bang(s)
    print(f(), tilde(s), s)
    var a = Acc(0)
    print(a.add(2, "x"), a.total)
    print(loop_str("s", 3), parse(" 12 "), parse("zz"), captured("q"))
    ys = ["p", "q"]
    print(drop_own(move ys), opt(None), opt(Some("v")), deflt(), deflt(5))
    print(list(down(3, "d")))
    print(block_on(later("w", 3)))
    t = spawn work(7, "t")
    print(t.join())
    print(par_map([1, 2, 3], lambda x: work(x, "p")))
"#;

/// A lambda bound to a name is typed by its annotation or its uses
/// (`g = lambda y: y + 6` then `g(1)`), and a function value in a global
/// is called by name in the compiled modes too (`G = lambda y: y * 3`,
/// `F = twice`, a `var` global rebound to another lambda).
#[test]
fn lambdas_bound_to_names_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_lambdas_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("l.pat"), LAMBDAS).unwrap();
    let want = "6 1 i 10 h!\nh? [3, 6]\n7 a! 8 7 1 i\n[-1, -2, -3] [7, 8, 9]\n";
    for args in [&["run", "l.pat"][..], &["run", "--interp", "l.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["l.pat", "-o", "lbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("lbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const LAMBDAS: &str = r#""""Lambdas bound to names, locals and globals."""

G = lambda y: y * 3
ID = lambda v: v

def twice(n: int) -> int:
    """Doc.

    n: a number.
    returns: twice n.
    """
    return n * 2

F = twice
var H = lambda s: s + "!"

class P:
    """A point.

    x: abscissa.
    """
    x: int

def main():
    """Main."""
    print(G(2), ID(1), ID("i"), F(5), H("h"))
    H = lambda s: s + "?"
    print(H("h"), [1, 2].map(G))
    g = lambda y: y + 6
    h: fn(str) -> str = lambda s: s + "!"
    px = lambda p: p.x * 2
    first = lambda xs: xs[0]
    id = lambda v: v
    print(g(1), h("a"), px(P(4)), first([7, 8]), id(1), id("i"))
    var xs = [1, 2, 3]
    neg = lambda n: -n
    print(xs.map(neg), xs.map(g))
"#;

/// A lambda with a `var` parameter takes a mutable borrow from its caller,
/// as a `def`'s `var` parameter does: it fits `fn(var Graph[V]) -> V`
/// (its type has the mode) and calls `var self` methods (patweb's derived cells), in
/// every mode.
#[test]
fn lambda_var_parameters_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_lambda_var_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("l.pat"), LAMBDA_VARS).unwrap();
    let want = "7 70 3\n12 120 6\n13 4\n[1, 2, 9]\n";
    for args in [&["run", "l.pat"][..], &["run", "--interp", "l.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["l.pat", "-o", "lbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("lbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const LAMBDA_VARS: &str = r#""""Lambdas with var parameters."""

class Graph[V: Clone]:
    """Cells.

    vals: id to value.
    computes: id to compute.
    reads: how many reads.
    """
    vals: dict[int, V]
    computes: dict[int, fn(var Graph[V]) -> V]
    reads: int

    def source(var self, v: V) -> int:
        """A source.

        v: its value.
        returns: its id.
        """
        var id = len(self.vals)
        self.vals[id] = v.clone()
        return id

    def derived(var self, compute: fn(var Graph[V]) -> V) -> int:
        """A derived cell, evaluated once.

        compute: its function.
        returns: its id.
        """
        var id = len(self.vals)
        self.computes[id] = compute
        var r = compute(self)
        self.vals[id] = r
        return id

    def get(var self, id: int) -> V:
        """Read, counting the reads.

        id: the cell.
        returns: its value.
        """
        self.reads += 1
        return self.vals[id].clone()

    def refresh(var self, id: int):
        """Recompute.

        id: the cell.
        """
        var compute = self.computes[id]
        var r = compute(self)
        self.vals[id] = r

def twice(f: fn(var Graph[int], int) -> int, g: var Graph[int]) -> int:
    """Call f twice.

    f: the function.
    g: the graph.
    returns: the second result.
    """
    f(g, 0)
    return f(g, 1)

def main():
    """Run."""
    var g: Graph[int] = Graph({}, {}, 0)
    var a = g.source(2)
    var b = g.source(5)
    var s = g.derived(lambda var gr: gr.get(a) + gr.get(b))
    var t = g.derived(lambda var gr: gr.get(s) * 10)
    print(g.vals[s], g.vals[t], g.reads)
    g.vals[a] = 7
    g.refresh(s)
    g.refresh(t)
    print(g.vals[s], g.vals[t], g.reads)
    var before = g.reads
    print(twice(lambda var gr, k: gr.get(s) + k, g), g.reads - before + 2)
    var xs = [1, 2]
    var app: fn(var list[int]) -> none = lambda var l: l.append(9)
    app(xs)
    print(xs)
"#;

/// `@staticmethod` makes a function of the type, called `C.make(...)`
/// (a value, `C.make`; inside C's methods too), of a generic class or
/// an enum as well; `Default`'s `default()` is the builtins' zero or empty
/// value and a class's `@trait(Default)` impl, called `V.default()`
/// through the bound (patweb's placeholder cell), in every mode.
#[test]
fn static_methods_and_default_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_static_default_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.pat"), STATICS).unwrap();
    let want = "3 5 7 1 [5] point\nsq 1\n0 0.0 false [] true [] {} {} None (0, , [])\n0 0 [x] 0 [3]\n10 11 <>\n";
    for args in [&["run", "s.pat"][..], &["run", "--interp", "s.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["s.pat", "-o", "sbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("sbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const STATICS: &str = r#""""Static methods and Default."""

trait Named:
    """Has a label."""
    def label() -> str

@clone
class P:
    """A point.

    x: abscissa.
    y: ordinate.
    """
    x: int
    y: int

    @staticmethod
    def diag(n: int) -> P:
        """On the diagonal.

        n: the coordinate.
        returns: (n, n).
        """
        return P(n, n)

    def moved(self, d: int) -> P:
        """Moved along the diagonal.

        d: the step.
        returns: the point.
        """
        return P.diag(d + self.x)

    @trait(Default)
    @staticmethod
    def default() -> P:
        """The origin.

        returns: (0, 0).
        """
        return P.diag(0)

    @trait(Named)
    @staticmethod
    def label() -> str:
        """The label.

        returns: it.
        """
        return "point"

class Bag[T]:
    """A bag.

    items: its items.
    """
    items: list[T]

    @staticmethod
    def of(x: own T) -> Bag[T]:
        """A bag of one.

        x: the item.
        returns: the bag.
        """
        return Bag([x])

    @trait(Default)
    @staticmethod
    def default() -> Bag[T]:
        """An empty bag.

        returns: it.
        """
        return Bag([])

enum Shape:
    """A shape.

    Dot: a dot.
    Sq: a square.
    """
    Dot
    Sq(int)

    @staticmethod
    def unit() -> Shape:
        """The unit square.

        returns: it.
        """
        return Sq(1)

class Graph[V: Default + Clone + Eq + Display]:
    """patweb's cells: a placeholder before the first evaluation.

    vals: id to value.
    computes: id to compute.
    """
    vals: dict[int, V]
    computes: dict[int, fn(var Graph[V]) -> V]

    def derived(var self, compute: fn(var Graph[V]) -> V) -> int:
        """A derived cell.

        compute: its function.
        returns: its id.
        """
        var id = len(self.vals)
        self.vals[id] = V.default()
        self.computes[id] = compute
        var r = compute(self)
        self.vals[id] = r
        return id

    def get(self, id: int) -> V:
        """Read.

        id: the cell.
        returns: its value.
        """
        return self.vals[id].clone()

def zero[V: Default](tag: str) -> V:
    """V's default.

    tag: unused.
    returns: the default.
    """
    return V.default()

def label_of[T: Named](x: T) -> str:
    """T's label.

    x: a value of T.
    returns: the label.
    """
    return T.label()

def main():
    """Run."""
    var f = P.diag
    print(P.diag(3).x, P.diag(1).moved(4).y, f(7).y, len(Bag.of("s").items), Bag.of(5).items, label_of(P(1, 2)))
    match Shape.unit():
        case Sq(n):
            print("sq", n)
        case Dot:
            print("dot")
    var i: int = zero("i")
    var fl: float = zero("f")
    var b: bool = zero("b")
    var s: str = zero("s")
    var c: char = zero("c")
    var l: list[int] = zero("l")
    var d: dict[str, int] = zero("d")
    var st: set[str] = zero("st")
    var o: Option[int] = zero("o")
    var t: tuple[int, str, list[float]] = zero("t")
    print(i, fl, b, f"[{s}]", c == '\0', l, d, st, o, t)
    var p: P = zero("p")
    var g: Bag[str] = zero("g")
    var pt: tuple[P, int] = zero("pt")
    l.append(3)
    g.items.append("x")
    print(p.x, p.y, g.items, pt[0].y, l)
    var cells: Graph[int] = Graph({}, {})
    var a = cells.derived(lambda var gr: len(gr.vals) * 10)
    var e = cells.derived(lambda var gr: gr.get(a) + 1)
    var texts: Graph[str] = Graph({}, {})
    var w = texts.derived(lambda var gr: f"<{gr.vals[0]}>")
    print(cells.get(a), cells.get(e), texts.get(w))
"#;

/// A type parameter's default (`class Graph[V: Clone = CellVal]`, an
/// enum's, a generic function's): a use that leaves it open takes it, an
/// inferred argument wins, an annotation may omit it (`g: Graph`), and a
/// default may name the parameters before it (`Pair[A, B = A]`), in
/// every mode.
#[test]
fn default_type_parameters_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_type_defaults_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("d.pat"), TYPE_DEFAULTS).unwrap();
    let want = "0 1 1 1\n3 xy\nNothing\n5\n[z] [4]\n0 0 Graph(vals = {}, next_id = 0) 4.0\n";
    for args in [&["run", "d.pat"][..], &["run", "--interp", "d.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["d.pat", "-o", "dbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("dbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const TYPE_DEFAULTS: &str = r#""""Default type parameters."""

enum CellVal:
    """A value.

    Int: an int.
    Str: a string.
    """
    Int(int)
    Str(str)

class Graph[V: Clone = CellVal]:
    """Cells.

    vals: id to value.
    next_id: the next id.
    """
    vals: dict[int, V]
    next_id: int

    def put(var self, v: V) -> int:
        """Store.

        v: the value.
        returns: its id.
        """
        var id = self.next_id
        self.next_id += 1
        self.vals[id] = v.clone()
        return id

class Pair[A, B = A]:
    """Two values.

    a: the first.
    b: the second.
    """
    a: A
    b: B

enum Maybe[T = int]:
    """Maybe a T.

    Nothing: none.
    Just: one.
    """
    Nothing
    Just(T)

def empty[T = str]() -> list[T]:
    """An empty list.

    returns: it.
    """
    return []

def count(g: Graph) -> int:
    """How many cells.

    g: the graph.
    returns: the count.
    """
    return len(g.vals)

def main():
    """Run."""
    var g = Graph({}, 0)
    var a = g.put(Int(3))
    var h = Graph({}, 0)
    h.put(5)
    var k: Graph = Graph({}, 0)
    k.put(Str("s"))
    print(a, count(g), count(k), len(h.vals))
    var p = Pair(1, 2)
    var q: Pair[str] = Pair("x", "y")
    print(p.a + p.b, q.a + q.b)
    var m = Nothing
    print(m)
    var j: Maybe = Just(4)
    match j:
        case Just(n):
            print(n + 1)
        case Nothing:
            print("nothing")
    var e = empty()
    e.append("z")
    var f = empty()
    f.append(4)
    print(e, f)
    var z = Graph({}, 0)
    var w = empty()
    var pp = Pair(1.5, 2.5)
    print(len(z.vals), len(w), z, pp.a + pp.b)
"#;

/// Explicit type arguments: `Graph[CellVal](...)` constructs a
/// `Graph[CellVal]`, a missing defaulted argument takes its default,
/// `empty[str]()` calls a generic function at T = str, and `Box[T](...)`
/// inside a generic function or method uses its type parameter, in every
/// mode.
#[test]
fn explicit_type_arguments_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_ctor_type_args_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), TYPE_ARGS).unwrap();
    let want = "1 0\na [3]\n[z] 1 [a, a]\n[2.0] [5]\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["t.pat", "-o", "tbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const TYPE_ARGS: &str = r#""""Explicit type arguments: constructors and generic functions."""

enum CellVal:
    """A cell's value."""
    I(int)
    S(str)

class Graph[V: Clone]:
    """A graph of cells.

    vals: the values.
    next_id: the next cell id.
    order: the cells in order.
    """
    vals: dict[int, V]
    next_id: int
    order: list[int]

class Pair[A, B = A]:
    """A pair.

    a: the first.
    b: the second.
    """
    a: A
    b: B

class Box[T]:
    """A box.

    items: its items.
    """
    items: list[T]

    def twin(self) -> Box[T]:
        """Another empty box.

        returns: it.
        """
        return Box[T]([])

    @staticmethod
    def make(x: own T) -> Box[T]:
        """A box of one item.

        x: the item.
        returns: the box.
        """
        return Box[T]([move x])

def empty[T]() -> list[T]:
    """An empty list.

    returns: it.
    """
    return []

def boxes[T: Clone](x: T) -> list[Box[T]]:
    """Two boxes of x.

    x: the item.
    returns: the boxes.
    """
    var b = Box[T]([])
    b.items.append(x.clone())
    return [b, Box[T]([x.clone(), x.clone()])]

def main():
    """Entry."""
    var g = Graph[CellVal]({}, 0, [])
    g.vals[0] = I(3)
    print(len(g.vals), g.next_id)
    var p = Pair[int](1, 2)
    var q = Pair[str, list[int]]("a", [])
    q.b.append(p.a + p.b)
    print(q.a, q.b)
    var e = empty[str]()
    e.append("z")
    var bs = boxes[str]("a")
    print(e, len(bs[0].items), bs[1].items)
    var t = Box[float]([1.5]).twin()
    t.items.append(2)
    var m: Box[int] = Box.make[int](5)
    print(t.items, m.items)
"#;

/// `int()`, `float()`, `bool()` and `str()` are Python's empty values,
/// as `list()`, `set()` and `dict()` are, in every mode.
#[test]
fn zero_argument_conversions_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_zero_arg_conv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("z.pat"), ZERO_ARG_CONV).unwrap();
    let want = "0 0.0 false [] 0\n3 0.5 true x\n[1] {a} {k: 2} true true true true\n";
    for args in [&["run", "z.pat"][..], &["run", "--interp", "z.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["z.pat", "-o", "zbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("zbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const ZERO_ARG_CONV: &str = r#""""Zero-argument conversions."""

def main():
    """Run."""
    var i = int()
    var f = float()
    var b = bool()
    var s = str()
    print(i, f, b, f"[{s}]", len(s))
    i += 3
    s += "x"
    print(i, f + 0.5, not b, s)
    var xs: list[int] = list()
    var ys: set[str] = set()
    var d: dict[str, int] = dict()
    xs.append(1)
    ys.add("a")
    d["k"] = 2
    print(xs, ys, d, int() == 0, str() == "", float() == 0.0, bool() == false)
"#;

/// A function type carries its parameters' modes (`fn(var Ctr) -> int`):
/// calls through a function value write the caller's place, by value
/// types included, in every mode. ISSUES 52.3 and 52.4: a `var` def given
/// as `fn(Ctr) -> int` changed an immutable binding, and a `var` lambda
/// bound to a local was given to a builtin; both are compile errors now.
#[test]
fn function_type_modes_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fn_type_modes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.pat"), FN_TYPE_MODES).unwrap();
    let want = "1 1\n2 4 400 4\n2 11 3\n5 6\n";
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["m.pat", "-o", "mbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("mbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    // the ISSUES repros
    let plain = FN_TYPE_MODES.replace("def main():\n", "def old():\n    \"\"\"52.3.\"\"\"\n    c = Ctr(0)\n    f: fn(Ctr) -> int = bump\n    print(f(c), c.n)\n\ndef main():\n");
    let local = FN_TYPE_MODES.replace("def main():\n", "def old():\n    \"\"\"52.4.\"\"\"\n    var ys = [[1]]\n    g = lambda var xs: xs.append(9)\n    ys.map(g)\n    print(ys)\n\ndef main():\n");
    std::fs::write(dir.join("plain.pat"), plain).unwrap();
    std::fs::write(dir.join("local.pat"), local).unwrap();
    for (file, msg) in [
        ("plain.pat", "type mismatch: expected fn(Ctr) -> int, found fn(var Ctr) -> int: a parameter's mode (`var`, `own`) is part of a function's type, and this function's type is `fn(var Ctr) -> int`"),
        ("local.pat", "`g` takes a `var` parameter, and this builtin calls it with copies (its writes would be lost)"),
    ] {
        for args in [&["run", file][..], &["run", "--interp", file][..]] {
            let (ok, _, err) = pat(&dir, args);
            assert!(!ok && err.contains(msg), "{:?}: {}", args, err);
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", "errbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success() && String::from_utf8_lossy(&st.stderr).contains(msg), "{}", String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FN_TYPE_MODES: &str = r#""""Function types with modes."""

@copy
class P:
    """A point.

    x: x.
    """
    x: int

class Ctr:
    """A counter.

    n: the count.
    """
    n: int

def bump(c: var Ctr) -> int:
    """Bump.

    c: the counter.
    returns: its count.
    """
    c.n += 1
    return c.n

def inc(n: var int):
    """Inc.

    n: it.
    """
    n += 1

def movep(p: var P):
    """Move.

    p: it.
    """
    p.x += 10

def take(xs: own list[int]) -> int:
    """Take.

    xs: the list.
    returns: its length.
    """
    return len(xs)

def apply(f: fn(var Ctr) -> int, c: var Ctr) -> int:
    """Apply f twice.

    f: the function.
    c: the counter.
    returns: the second result.
    """
    f(c)
    return f(c)

def main():
    """Run."""
    var c = Ctr(0)
    var f: fn(var Ctr) -> int = bump
    print(f(c), c.n)
    var g = bump
    print(g(c), apply(bump, c), apply(lambda var k: k.n * 100, c), c.n)
    var k = 1
    var h: fn(var int) -> none = inc
    h(k)
    var p = P(1)
    var m = movep
    m(p)
    var t: fn(own list[int]) -> int = take
    var ys = [1, 2, 3]
    print(k, p.x, t(ys))
    var fs: list[fn(var Ctr) -> int] = [bump, g]
    print(fs[0](c), fs[1](c))
"#;

/// A type argument nothing fixes is a compile error at its use in every
/// mode (the interpreter printed 0, the compiled modes stopped on a
/// missing runtime function); an annotation, brackets, a later use or a
/// default fixes it.
#[test]
fn unfixed_type_arguments_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_unfixed_type_args_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("u.pat"), UNFIXED_OK).unwrap();
    let bad = UNFIXED_OK.replace("    var b = G[str]({})\n", "    var b = G({})\n");
    std::fs::write(dir.join("bad.pat"), bad).unwrap();
    let want = "0 0 {x: 1.5} 0 [3] [] 0 {k: 2}\n";
    for args in [&["run", "u.pat"][..], &["run", "--interp", "u.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["u.pat", "-o", "ubin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("ubin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let msg = "nothing fixes the type parameter `V` of `G` here: give the type it stands for, in an annotation (`var x: G[int] = G(...)`) or at the construction (`G[int](...)`)";
    for args in [&["run", "bad.pat"][..], &["run", "--interp", "bad.pat"][..]] {
        let (ok, _, err) = pat(&dir, args);
        assert!(!ok && err.contains(msg), "{:?}: {}", args, err);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["bad.pat", "-o", "badbin"]).current_dir(&dir).output().unwrap();
    assert!(!st.status.success() && String::from_utf8_lossy(&st.stderr).contains(msg), "{}", String::from_utf8_lossy(&st.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

const UNFIXED_OK: &str = r#""""Type arguments fixed in different ways."""

class G[V]:
    """A graph.

    d: cells.
    """
    d: dict[str, V]

class H[V = str]:
    """A defaulted one.

    d: cells.
    """
    d: dict[str, V]

def empty[T]() -> list[T]:
    """An empty list.

    returns: it.
    """
    return []

def size(g: G[float]) -> int:
    """Size.

    g: the graph.
    returns: its size.
    """
    return len(g.d)

def main():
    """Run."""
    var a: G[int] = G({})
    var b = G[str]({})
    var c = G({})
    c.d["x"] = 1.5
    var h = H({})
    var e = empty()
    e.append(3)
    var f: list[str] = empty()
    var gs = [G({})]
    gs[0].d["k"] = 2
    print(len(a.d), len(b.d), c.d, len(h.d), e, f, size(G({})), gs[0].d)
"#;

/// A box read from a shared parameter (or its fields) is not held while
/// later arguments run: nothing can give that place a new value, and the
/// hold is an atomic count on an object threads share (an aligner's index, 8
/// threads: 5x the CPU). Nor is a local's when no later argument names it
/// or calls a closure. A local a later argument names is still held.
#[test]
fn no_hold_on_frozen_parameters() {
    let dir = std::env::temp_dir().join(format!("pat_cli_frozen_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), FROZEN).unwrap();
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), "4 7 4 6 5 6\n", "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("tbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "4 7 4 6 5 6\n");
    // the functions whose body retains a box
    let ll = std::fs::read_to_string(dir.join("tbin.ll")).unwrap();
    let mut held = Vec::new();
    let mut cur = "";
    for line in ll.lines() {
        if let Some(rest) = line.strip_prefix("define ") {
            cur = rest.split('@').nth(1).and_then(|r| r.split('$').next()).unwrap_or("");
        } else if line.contains("call i64 @pat_retain(") && !held.contains(&cur) {
            held.push(cur);
        }
    }
    for f in ["frozen_arg", "frozen_recv", "local_arg", "local_recv"] {
        assert!(!held.contains(&f), "{} holds a box: {:?}", f, held);
    }
    for f in ["held_arg", "held_recv"] {
        assert!(held.contains(&f), "{} no longer holds its box: {:?}", f, held);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FROZEN: &str = r#""""Holds for frozen parameters."""

class Big:
    """A boxed value.

    xs: the numbers.
    """
    xs: list[int]

    def at(self, k: int) -> int:
        """A number.

        k: its index.
        returns: the number.
        """
        return self.xs[k]

def h(n: int) -> int:
    """One more.

    n: the number.
    returns: n + 1.
    """
    return n + 1

def g(b: Big, k: int) -> int:
    """The first number plus k.

    b: the value.
    k: the amount.
    returns: the sum.
    """
    return b.xs[0] + k

def frozen_arg(b: Big, n: int) -> int:
    """g on a shared parameter, a later argument calling h.

    b: the value.
    n: the number.
    returns: g's result.
    """
    return g(b, h(n))

def size(b: Big) -> int:
    """How many numbers.

    b: the value.
    returns: the count.
    """
    return len(b.xs)

def local_arg(n: int) -> int:
    """g on a local, the later argument calling a module function that
    cannot reach it.

    n: the number.
    returns: g's result.
    """
    var b = Big([n])
    return g(b, h(n))

def held_arg(n: int) -> int:
    """g on a local the later argument names.

    n: the number.
    returns: g's result.
    """
    var b = Big([n])
    return g(b, size(b))

def frozen_recv(b: Big, n: int) -> int:
    """A method of a shared parameter, its argument calling h.

    b: the value.
    n: the number.
    returns: the number at h(n).
    """
    return b.at(h(n))

def local_recv(n: int) -> int:
    """A method of a local, its argument calling h.

    n: the number.
    returns: the number at h(0).
    """
    var b = Big([n, n + 1, n + 2])
    return b.at(h(0))

def held_recv(n: int) -> int:
    """A method of a local, its argument naming it.

    n: the number.
    returns: the last number.
    """
    var b = Big([n, n + 1, n + 2])
    return b.at(size(b) - 1)

def main():
    """Print both."""
    print(frozen_arg(Big([1]), 2), local_arg(3), held_arg(3), frozen_recv(Big([5, 6]), 0), local_recv(4), held_recv(4))
"#;

/// Two-phase borrows (spec/ownership.md §4): a method call evaluates its
/// arguments, then borrows its receiver, in every mode. A scalar read
/// from the receiver in an argument is copied (`self.fail(self.pos, m)`,
/// `xs.append(len(xs))`, `self.inner.put(len(self.inner.vals))`); a part
/// passed as itself is borrowed for the call, and the error says to pass
/// a clone. An argument giving the receiver's place a new value
/// (`i.put(i.reset())`, `xs.append(swap(xs))`) leaves the call on the
/// value read, as the interpreter does (the compiled modes hold it).
#[test]
fn two_phase_borrows_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_two_phase_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), TWO_PHASE).unwrap();
    let want = "[1, 2, 2]\n9\n13\no3\n[3: x, 3: y] [7, 1] 13 new13 [113]\n2 2\n[42] [9]\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(st.stderr.is_empty(), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let rejected: [(&str, &[&str]); 5] = [
        (
            "print(self.eval(self.nodes[0]))",
            &["cannot mutably borrow `self`", "the argument `self.nodes[0]` borrows a part of `self`", "`self.nodes[0].clone()`", "`var v = self.nodes[0].clone()`", "decorate class `Node` with `@clone`"],
        ),
        ("print(self.eval(self.first()))", &["the argument `self.first()` borrows a part of `self`"]),
        ("self.rename(self.name)", &["the argument `self.name` borrows a part of `self`", "`self.name.clone()`"]),
        ("self.inner.take(self.inner.vals)", &["cannot mutably borrow `self.inner`", "`self.inner.vals.clone()`"]),
        ("var n = self.nodes[0]\n        print(self.eval(n))", &["cannot mutably borrow `self`: it is already borrowed by `n`"]),
    ];
    for (k, (body, msgs)) in rejected.iter().enumerate() {
        let file = format!("r{}.pat", k);
        std::fs::write(dir.join(&file), TWO_PHASE_REJECTED.replace("BODY", body)).unwrap();
        for args in [&["run", file.as_str()][..], &["run", "--interp", file.as_str()][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            let stderr = String::from_utf8_lossy(&st.stderr);
            for m in msgs.iter() {
                assert!(stderr.contains(m), "{:?}: {}", args, stderr);
            }
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", "rbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&st.stderr).contains(msgs[0]), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const TWO_PHASE_REJECTED: &str = r#""""Parts of the receiver borrowed across a mutating call."""


class Node:
    """A node.

    v: a value.
    """
    v: int


class Inner:
    """A list holder.

    vals: the values.
    """
    vals: list[int]

    def take(var self, v: list[int]):
        """Take a list.

        v: the list.
        """
        self.vals = v.clone()


class E:
    """An evaluator.

    nodes: the nodes.
    name: a name.
    inner: a list holder.
    """
    nodes: list[Node]
    name: str
    inner: Inner

    def first(self) -> ref Node:
        """The first node.

        returns: it.
        """
        return self.nodes[0]

    def eval(var self, n: Node) -> int:
        """Drop the nodes.

        n: a node.
        returns: its value.
        """
        self.nodes = []
        return n.v

    def rename(var self, old: str):
        """Rename.

        old: the old name.
        """
        self.name = old

    def run(var self):
        """Run."""
        BODY


def main():
    """Run."""
    var e = E([Node(1)], "a", Inner([]))
    e.run()
"#;

const TWO_PHASE: &str = r#""""Two-phase borrows: arguments first, then the receiver."""


@clone
class Node:
    """A node.

    v: a value.
    """
    v: int


class Inner:
    """A list holder.

    vals: the values.
    """
    vals: list[int]

    def put(var self, v: int):
        """Append a value.

        v: the value.
        """
        self.vals.append(v)

    def reset(var self) -> int:
        """Replace self.

        returns: 1.
        """
        self = Inner([42])
        return 1


class P:
    """A parser.

    pos: a position.
    errs: the errors.
    items: the items.
    count: a counter.
    nodes: the nodes.
    name: a name.
    inner: a list holder.
    """
    pos: int
    errs: list[str]
    items: list[int]
    count: int
    nodes: list[Node]
    name: str
    inner: Inner

    def fail(var self, at: int, msg: str):
        """Record an error.

        at: the position.
        msg: the message.
        """
        self.errs.append(f"{at}: {msg}")

    def eval(var self, n: Node) -> int:
        """Count a node, dropping the nodes.

        n: the node.
        returns: the counter.
        """
        self.nodes = []
        self.count += n.v
        return self.count

    def rename(var self, old: str) -> str:
        """Rename.

        old: the old name.
        returns: the old name.
        """
        self.name = "new" + str(self.count)
        return old

    def grow(var self) -> int:
        """Replace the list holder.

        returns: 5.
        """
        self.inner = Inner([100 + self.count])
        return 5

    def step(var self):
        """Step."""
        self.fail(self.pos, "x")
        self.items.append(self.count)
        self.items.append(len(self.items))
        self.inner.put(self.count)
        self.inner.put(len(self.inner.vals))
        print(self.eval(self.nodes[0].clone()))
        self.nodes.append(Node(4))
        var n = self.nodes[0].clone()
        print(self.eval(n))
        print(self.rename(self.name.clone()))
        self.inner.put(self.grow())


class Pt:
    """A point.

    x: x.
    y: y.
    """
    x: int
    y: int

    def move_to(var self, x: int, y: int):
        """Move.

        x: the new x.
        y: the new y.
        """
        self.x = x
        self.y = y


def swap(xs: var list[int]) -> int:
    """Replace a list.

    xs: the list.
    returns: 7.
    """
    xs = [9]
    return 7


def main():
    """Run."""
    var xs = [1, 2]
    xs.append(len(xs))
    print(xs)
    var p = P(3, [], [], 7, [Node(2)], "o" + str(len(xs)), Inner([]))
    p.step()
    p.fail(p.pos, "y")
    print(p.errs, p.items, p.count, p.name, p.inner.vals)
    var q = Pt(1, 2)
    q.move_to(q.x + 1, q.y)
    print(q.x, q.y)
    var i = Inner([])
    i.put(i.reset())
    xs.append(swap(xs))
    print(i.vals, xs)
"#;

const GUIDE: &str = r#""""The guide's fixes."""

def f(x: int) -> int throws ValueError:
    """Its argument, or an error.

    x: a number.
    returns: x.
    throws ValueError: x is negative.
    """
    if x < 0:
        raise ValueError("negative")
    return x

def h(k: int) -> str throws ValueError:
    """A text, or an error.

    k: a number.
    returns: a text.
    throws ValueError: k is negative.
    """
    if k < 0:
        raise ValueError("negative")
    return "ok" + str(k)

def g(x: int) -> int:
    """One more.

    x: a number.
    returns: x + 1.
    """
    return x + 1

def main() -> int throws ValueError:
    """Run.

    returns: 5.
    throws ValueError: never.
    """
    print(try f(2) except 0, try f(-1) except 0)
    print(g(try f(2) except 0), try h(2) except "no", try h(-2) except "no")
    print(try f(-1) except 9, 7)
    var xs = [1, 2]
    print(xs.extend([4]), xs.append(0), xs)
    return f(5)
"#;

/// int widens to float where a float is expected, as in Python, in every
/// mode: mixed arithmetic and comparisons, a float variable, field,
/// argument, return value, collection element, `max`/`min`, a
/// conditional; an integer `/` or `%` whose result would be widened is a
/// compile error, and `float32` takes an int by conversion only.
#[test]
fn int_float_widening_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_widen_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.pat"), WIDEN).unwrap();
    let want = "4.5 1.5 2.5 2.25 1.5 1.5\ntrue true true true false true true\n3.0\n2.0\n5.0\n1.5 2.0\n3.0 2.5\n1.5 2.0\n3.0\n[0.0, 1.5]\n[3.0, 2.0, 2.5]\n[2.0, 2.0, 3.0]\n3.0 0.5\n2.0 3.0\n2\n2.5 2.5 3 3.0\n0.5 3.0\n2.0 4.5 4.0\n(3.0, 2)\n2.0 [[1.0], [2.5]]\n1.25 10.0 1.4142135623730951 1.4142135623730951 25.0 1.4142135623730951\n6.0 true [2.0, 6.0]\n1.5\n";
    for args in [&["run", "w.pat"][..], &["run", "--interp", "w.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "wbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("wbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let head = "def g(x: float) -> float:\n    \"\"\"G.\n\n    x: x.\n    returns: x.\n    \"\"\"\n    return x\n\ndef main():\n    \"\"\"Run.\"\"\"\n    a = len(\"abcdefg\")\n    b = 2\n    x = 1.5\n";
    let rejected = [
        ("var f: float = a / b\n    print(f)\n", "integer `/` truncates: write `float(a) / b`"),
        ("print(x * (a / b))\n", "integer `/` truncates"),
        ("print(g(a / b + 1))\n", "integer `/` truncates"),
        ("print(a / b < x)\n", "integer `/` truncates"),
        ("print([a % b, x])\n", "integer `%` is an integer remainder: write `float(a) % b`"),
        ("var h: float32 = a\n    print(h)\n", "type mismatch: expected float32, found int"),
        ("var k: int = x\n    print(k)\n", "type mismatch: expected int, found float"),
    ];
    for (i, (body, msg)) in rejected.iter().enumerate() {
        let file = format!("r{}.pat", i);
        std::fs::write(dir.join(&file), format!("\"\"\"R.\"\"\"\n\n{}    {}", head, body)).unwrap();
        for args in [&["run", &file][..], &["run", "--interp", &file][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([&file, "-o", "rbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const WIDEN: &str = r#""""Int to float widening."""

from std.math import sqrt


class P:
    """A point.

    x: across.
    y: up.
    """

    x: float
    y: float


def half(x: float) -> float:
    """Half.

    x: a number.
    returns: x / 2.
    """
    return x / 2.0


def back(n: int) -> float:
    """The int as a float.

    n: a number.
    returns: n.
    """
    return n


def main():
    """Run."""
    n = 3
    m = 2
    print(n + 1.5, n * 0.5, n - 0.5, 1.5 ** m, n / 2.0, 7.5 % n)
    print(n < 3.5, 2 == 2.0, n == 3.0, 2.5 > m, n != 3.0, 1 <= n, n <= 4.5)
    var f: float = n
    print(f)
    f = m
    print(f)
    f += n
    print(f)
    print(half(n), back(m))
    p = P(n, 2.5)
    print(p.x, p.y)
    q = P(y = m, x = 1.5)
    print(q.x, q.y)
    var r = P(0.5, 0.5)
    r.x = n
    print(r.x)
    xs = [0, 1.5]
    print(xs)
    ys = [n, m, 2.5]
    print(ys)
    var zs: list[float] = [n, m]
    zs.append(n)
    zs[0] = m
    print(zs)
    d = {"a": n, "b": 0.5}
    print(d["a"], d["b"])
    var e: dict[str, float] = {"k": m}
    e["j"] = n
    print(e["k"], e["j"])
    s = {n, 2.5}
    print(len(s))
    print(max(1, 2.5), min(n, 2.5), max(n, m), max(0.5, n))
    c = n if n > 5 else 0.5
    print(c, (n if n < 5 else 0.5))
    print(sqrt(m * 2), sum([n, 1.5]), sum([1.5, 2.5]))
    t: tuple[float, int] = (n, m)
    print(t)
    var g: float = 2
    print(g, [[1], [2.5]])
    print(1 / 4 * f, f * 2, 2 ** 0.5, m ** 0.5, f ** m, sqrt(2))
    var total = 0.0
    for k in range(4):
        total += k
    print(total, total > m, [m, total])
    print(half(len(ys)))
"#;

const FIXES: &str = r#""""The study's four fixes."""

def finish(code: int):
    """End the program.

    code: the status.
    """
    print("bye")
    exit(code)

def main():
    """Run."""
    var st: list[int] = [3]
    st.append(st[len(st) - 1])
    var d: dict[str, int] = {"a": 1}
    d.set("a", d.get("a").unwrap() + 1)
    d.set("b", d.get("b").unwrap_or(0) + 5)
    var r: Result[str, IoError] = Ok("line")
    print(st, d.get("a").unwrap(), d.get("b").unwrap(), r.unwrap_or(""))
    var e: Result[int, ValueError] = Err(ValueError("x"))
    print(e.unwrap_or(7), "x".parse_int().unwrap_or(-1))
    finish(3)
    print("not reached")
"#;

/// A global used in a loop that calls nothing is kept in a register
/// through the loop (lir::promote_globals): stored before each call, so a
/// function the loop calls, and a panic's report, see its value.
#[test]
fn globals_promoted_in_loops() {
    let dir = std::env::temp_dir().join(format!("pat_cli_promote_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("g.pat"), PROG).unwrap();
    let want = "peek 15\n45 1000 true true\n";
    for args in [&["run", "g.pat"][..], &["run", "--interp", "g.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok, "{:?}", args);
        assert_eq!(out, want, "{:?}: {}", args, err);
        assert!(err.contains("IndexError"), "{:?}: {}", args, err);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["g.pat", "-o", "gbin", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("gbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    let _ = std::fs::remove_dir_all(&dir);
}

const PROG: &str = r#""""Globals in loops."""

var total = 0
var scale = 1.5
var seen = false

def peek() -> int:
    """The running total.

    returns: total.
    """
    return total

for i in range(10):
    total += i
    if i == 5:
        print("peek", peek())
var k = 0
while k < 1000:
    scale = scale * 1.001
    k += 1
    if k == 500:
        seen = true
print(total, k, seen, scale > 4.07 and scale < 4.08)
for i in range(5):
    total += 1
    if i == 3:
        var xs: list[int] = []
        print(xs[total])
"#;

/// A JIT session keeps its scalar globals in cells its snippets load and
/// store (a top-level loop runs at a compiled program's speed): a global
/// read by a function compiled before, one changing type and back, the
/// progress of a loop a panic stops, floats, bools and chars.
#[test]
fn repl_scalar_globals_in_cells() {
    let session = "var n = 0\nfor i in range(1000):\n    n += i\n\nn\ndef get() -> int:\n    return n\n\nget()\nfor i in range(10):\n    n += 1\n    if i == 5:\n        [1][3]\n\n\nget()\nvar n = \"s\"\nn\nvar n = 9\nn + get()\nvar f = 1.5\nf = f * 2.0\nflag = true\nc = 'z'\nprint(flag, c, f)\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat");
    use std::io::Write;
    child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut lines: Vec<String> = text.lines().skip(1).map(|l| l.replace(">>> ", "").replace("... ", "")).collect();
    lines.retain(|l| !l.trim().is_empty());
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(lines, vec!["499500", "499500", "499506", "s", "18", "true z 3.0"], "{}", err);
    assert!(err.contains("IndexError"), "{}", err);
}

/// The REPL compiles each snippet in memory (`pat`) or interprets it
/// (`pat repl --interp`): the same session gives the same output —
/// globals, functions and classes across snippets, a redefinition, an
/// echoed value, a panic that the session survives.
#[test]
fn jit_and_interpreted_repls_agree() {
    let session = "x = 41\nx + 1\ndef double(n: int) -> int:\n    return n * 2\n\nprint(double(x))\nclass P:\n    a: int\n    def get(self) -> int:\n        return self.a\n\nvar p = P(5)\np.get()\nvar xs = [1, 2, 3]\nxs.append(4)\nxs\n[1, 2][5]\nprint(\"still alive\", len(xs))\ndef double(n: int) -> int:\n    return n * 3\n\ndouble(2)\n";
    let run = |args: &[&str]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("cannot run pat");
        use std::io::Write;
        child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        // the values and messages, without the banner and the prompts
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut lines: Vec<String> = text.lines().skip(1).map(|l| l.replace(">>> ", "").replace("... ", "")).collect();
        lines.retain(|l| !l.trim().is_empty());
        (lines, String::from_utf8_lossy(&out.stderr).to_string())
    };
    let (jit, jit_err) = run(&[]);
    let (interp, interp_err) = run(&["repl", "--interp"]);
    assert_eq!(jit, vec!["42", "82", "5", "[1, 2, 3, 4]", "still alive 4", "6"], "{}", jit_err);
    assert_eq!(jit, interp, "{}", interp_err);
    assert!(jit_err.contains("IndexError: list index out of bounds"), "{}", jit_err);
}

/// The JIT REPL compiles the runtime library once: a later snippet
/// compiles its own code and what it changes, and imports the rest. A
/// redefinition compiles again what was compiled against the old one: a
/// function compiled calling the old definition calls the new one.
#[test]
fn repl_compiles_only_what_changed() {
    let session = "class P:\n    a: int\n\ndef mk(n: int) -> P:\n    return P(n)\n\ndef first(n: int) -> int:\n    var p = mk(n)\n    return p.a\n\nprint(first(7))\ndef twice[T: Clone](x: T) -> list[T]:\n    return [x.clone(), x.clone()]\n\nprint(twice(3))\ndef mk(n: int) -> P:\n    return P(n * 10)\n\nprint(first(7), twice(\"s\"))\nprint(len([1, 2, 3]))\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .env("PAT_TIME", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat");
    use std::io::Write;
    child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    let mut lines: Vec<String> = text.lines().skip(1).map(|l| l.replace(">>> ", "").replace("... ", "")).collect();
    lines.retain(|l| !l.trim().is_empty());
    assert_eq!(lines, vec!["7", "[3, 3]", "70 [s, s]", "3"], "{}", err);
    // the functions each snippet compiled: the library with the first,
    // a handful after
    let counts: Vec<usize> = err
        .lines()
        .filter_map(|l| l.strip_prefix("[time] lir ").and_then(|r| r.split(" (").nth(1)).and_then(|r| r.split(' ').next()).and_then(|n| n.parse().ok()))
        .collect();
    assert!(counts.len() >= 8 && counts[0] > 1000, "{:?}\n{}", counts, err);
    assert!(counts[1..].iter().all(|&n| n < 40), "{:?}", counts);
}

/// A 50-cell notebook for the engine's tests (`pat kernel`): three
/// cells of setup (a global a function reads, a list, a class with a
/// `var self` method and a value of it), then groups of four: a value
/// of its own, one computed from it, that one appended to the list (in
/// place), and one reading the list through the function.
pub fn notebook_cells(a10: &str) -> Vec<String> {
    let mut cells = vec![
        "var base = 10\n".to_string(),
        "def scale(x: int) -> int:\n    return x * base\n".to_string(),
        "var xs: list[int] = []\nclass Acc:\n    total: int\n    def add(var self, n: int):\n        self.total += n\n\nvar acc = Acc(0)\n".to_string(),
    ];
    for i in 3..50 {
        cells.push(match (i - 3) % 4 {
            0 if i == 11 => format!("var a{} = {}\n", i, a10),
            0 => format!("var a{} = {}\n", i, i),
            1 => format!("var b{} = a{} * 2\n", i, i - 1),
            2 => format!("xs.append(b{})\nacc.add(b{})\n", i - 1, i - 1),
            _ => format!("var c{} = len(xs) + scale(1) + acc.total\nprint(c{})\n", i, i),
        });
    }
    cells
}

/// Drive `pat kernel` with JSON requests; the answers.
fn kernel_session(requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .arg("kernel")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat kernel");
    use std::io::Write;
    let mut input = String::new();
    for r in requests {
        input.push_str(&r.to_string());
        input.push('\n');
    }
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let answers: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{}: {}\n{}", e, l, String::from_utf8_lossy(&out.stderr)))).collect();
    assert_eq!(answers.len(), requests.len() + 1, "{}\n{}", text, String::from_utf8_lossy(&out.stderr));
    answers[1..].to_vec()
}

/// An interrupt (SIGINT) stops the cell the kernel runs, a recursion or a
/// loop, and the session goes on with its state; between cells it is
/// ignored. An interrupt that arrives while the kernel still compiles
/// the cell is one between cells, and the time to compile it depends on
/// the machine's load (75 ms on a quiet 56-core server, more than 300 ms
/// with the other tests running there): the test sends the interrupt
/// every 300 ms until the cell answers, and ends the kernel after two
/// minutes of them.
#[cfg(unix)]
#[test]
fn kernel_cell_stops_at_an_interrupt() {
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .arg("kernel")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat kernel");
    let pid = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let mut ask = |req: serde_json::Value, interrupt: bool| -> serde_json::Value {
        writeln!(stdin, "{}", req).unwrap();
        stdin.flush().unwrap();
        let answered = std::sync::Arc::new(AtomicBool::new(false));
        let sender = interrupt.then(|| {
            let answered = answered.clone();
            std::thread::spawn(move || {
                for _ in 0..400 {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    if answered.load(Ordering::SeqCst) {
                        return;
                    }
                    Command::new("kill").args(["-INT", &pid.to_string()]).status().unwrap();
                }
                Command::new("kill").args(["-KILL", &pid.to_string()]).status().unwrap();
            })
        });
        let mut l = String::new();
        stdout.read_line(&mut l).unwrap();
        answered.store(true, Ordering::SeqCst);
        // the sender is over before the next request: an interrupt it
        // sent after the answer arrives between cells
        if let Some(sender) = sender {
            sender.join().unwrap();
        }
        assert!(!l.is_empty(), "pat kernel ended without an answer: its cell did not stop at an interrupt in two minutes");
        serde_json::from_str(&l).unwrap()
    };
    let fib = "def fib(n: int) -> int:\n    \"\"\"F.\n\n    n: n.\n    returns: it.\n    \"\"\"\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n";
    ask(json!({"op": "append", "source": "var xs = [1, 2]\n"}), false);
    ask(json!({"op": "append", "source": fib}), false);
    for src in ["print(fib(90))\n", "var i = 0\nwhile true:\n    i += 1\n"] {
        let r = ask(json!({"op": "append", "source": src}), true);
        assert!(r["cell"]["output"].as_str().unwrap().contains("panic: interrupted"), "{}", r);
    }
    Command::new("kill").args(["-INT", &pid.to_string()]).status().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let r = ask(json!({"op": "append", "source": "print(fib(20), xs)\n"}), false);
    assert_eq!(r["cell"]["output"], "6765 [1, 2]\n", "{}", r);
    drop(stdin);
    child.wait().unwrap();
}

/// The notebook engine: editing a cell runs it and the cells that read
/// or change what it changed, in order; the others are put back as they
/// were. The state after the edit is the state of the edited notebook
/// run from the start.
#[test]
fn notebook_edit_runs_the_dependent_cells() {
    use serde_json::json;
    let cells = notebook_cells("11");
    let edited = notebook_cells("1000");
    // cell 11 is a value of its own (`var a11 = 11`): its edit changes
    // b12, appended to the list and to the accumulator by cell 13; every
    // later cell appending (in place) or reading the list and the
    // accumulator runs again, the other values and computations do not
    let mut expected: Vec<usize> = vec![11, 12, 13];
    for i in 14..50 {
        if (i - 3) % 4 >= 2 {
            expected.push(i);
        }
    }
    let answers = kernel_session(&[
        json!({"op": "run_all", "cells": cells}),
        json!({"op": "edit", "index": 11, "source": edited[11]}),
        json!({"op": "state"}),
    ]);
    for c in answers[0]["cells"].as_array().unwrap() {
        assert!(c["error"].is_null(), "{}", c);
    }
    let ran: Vec<usize> = answers[1]["ran"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
    assert_eq!(ran, expected);
    let fresh = kernel_session(&[json!({"op": "run_all", "cells": edited}), json!({"op": "state"})]);
    assert_eq!(answers[2]["state"], fresh[1]["state"]);
    // the edited value reached the last computation: c46 = the 11
    // appends before it + scale(1) + the accumulated values (b12 = 2000)
    let state = answers[2]["state"].as_array().unwrap();
    let get = |n: &str| state.iter().find(|e| e["name"] == n).unwrap()["value"].clone();
    assert_eq!(get("a11"), json!("1000"));
    let total: usize = (4..46).filter(|i| (i - 3) % 4 == 1).map(|i| if i == 12 { 2000 } else { 2 * (i - 1) }).sum();
    assert_eq!(get("c46"), json!(format!("{}", 11 + 10 + total)));
    // the cells' outputs: the ones put back keep theirs
    let out = |a: &serde_json::Value, i: usize| a["cells"][i]["output"].clone();
    assert_eq!(out(&answers[1], 46), out(&fresh[0], 46));
    assert_eq!(out(&answers[1], 6), out(&answers[0], 6));
}

/// The engine follows a name through the functions that read it: `base`
/// is read by `scale`'s body only, so its edit runs the cells calling
/// `scale`. Deleting and inserting cells: the state is the one of the
/// notebook run from the start.
#[test]
fn notebook_follows_names_through_functions() {
    use serde_json::json;
    let cells = notebook_cells("11");
    let mut expected: Vec<usize> = vec![0, 1];
    expected.extend((3..50).filter(|i| (i - 3) % 4 == 3));
    let answers = kernel_session(&[
        json!({"op": "run_all", "cells": cells}),
        json!({"op": "edit", "index": 0, "source": "var base = 20\n"}),
        json!({"op": "delete", "index": 20}),
        json!({"op": "insert", "index": 5, "source": "acc.add(7)\n"}),
        json!({"op": "state"}),
    ]);
    let ran: Vec<usize> = answers[1]["ran"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
    assert_eq!(ran, expected);
    let mut edited = cells.clone();
    edited[0] = "var base = 20\n".to_string();
    edited.remove(20);
    edited.insert(5, "acc.add(7)\n".to_string());
    let fresh = kernel_session(&[json!({"op": "run_all", "cells": edited}), json!({"op": "state"})]);
    assert_eq!(answers[4]["state"], fresh[1]["state"]);
}

/// A notebook's state saved (the value codec) and opened again in
/// another kernel: no cell runs, the state is the same; an edit then
/// runs the cells it would have; a cell whose source changed in the file
/// runs, with the cells that depend on it.
#[test]
fn notebook_reopens_without_running() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("pat_nb_state_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("nb.state").to_string_lossy().to_string();
    let cells = notebook_cells("11");
    let first = kernel_session(&[json!({"op": "run_all", "cells": cells}), json!({"op": "save_state", "path": path}), json!({"op": "state"})]);
    assert_eq!(first[1]["saved"], json!(path), "{}", first[1]);
    let edited = notebook_cells("1000");
    let mut changed_file = cells.clone();
    changed_file[11] = edited[11].clone();
    let second = kernel_session(&[
        json!({"op": "open_state", "path": path, "cells": cells}),
        json!({"op": "state"}),
        json!({"op": "edit", "index": 11, "source": edited[11]}),
        json!({"op": "state"}),
        json!({"op": "open_state", "path": path, "cells": changed_file}),
        json!({"op": "state"}),
    ]);
    assert_eq!(second[0]["ran"], json!([]), "{}", second[0]);
    assert_eq!(second[1]["state"], first[2]["state"]);
    // the outputs come back too
    assert_eq!(second[0]["cells"][46]["output"], first[0]["cells"][46]["output"]);
    let mut expected: Vec<usize> = vec![11, 12, 13];
    expected.extend((14..50).filter(|i| (i - 3) % 4 >= 2));
    assert_eq!(second[2]["ran"], json!(expected));
    let fresh = kernel_session(&[json!({"op": "run_all", "cells": edited}), json!({"op": "state"})]);
    assert_eq!(second[3]["state"], fresh[1]["state"]);
    assert_eq!(second[4]["ran"], json!(expected));
    assert_eq!(second[5]["state"], fresh[1]["state"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The value codec writes every kind of value the cells bind (a value it
/// cannot write, a function's, makes its cell run again on opening).
#[test]
fn notebook_state_keeps_every_kind_of_value() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("pat_nb_kinds_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("nb.state").to_string_lossy().to_string();
    let cells: Vec<String> = vec![
        "var s = \"héllo\"\nvar f = 2.5\nvar c = 'x'\nvar b = true\n",
        "var d: dict[str, list[float]] = {\"a\": [1.0, 2.5], \"b\": []}\nvar st = {3, 1, 2}\nvar t = (1, \"two\", 3.0)\n",
        "enum Shape:\n    Circle(float)\n    Rect(float, float)\n    Empty\n\nvar shapes = [Circle(1.5), Rect(2.0, 3.0), Empty]\nvar o: Option[int] = Some(4)\nvar n: Option[str] = None\n",
        "class P:\n    name: str\n    xs: list[int]\n    w: float = 0.5\n\nvar ps = [P(\"a\", [1, 2]), P(\"b\", [], 1.5)]\nvar u8s: list[uint8] = [1, 255]\n",
        "var arr: ndarray[float, 2] = ndarray([[1.0, 2.0], [3.0, 4.0]])\ndef inc(x: int) -> int:\n    return x + 1\n\nvar g = inc\n",
        "var total = len(s) + len(d) + len(ps) + int(arr.sum())\n",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let first = kernel_session(&[json!({"op": "run_all", "cells": cells}), json!({"op": "save_state", "path": path}), json!({"op": "state"})]);
    for c in first[0]["cells"].as_array().unwrap() {
        assert!(c["error"].is_null(), "{}", c);
    }
    let second = kernel_session(&[json!({"op": "open_state", "path": path, "cells": cells}), json!({"op": "state"})]);
    // the lambda's cell runs again; the cell after it reads `arr`, which
    // that cell bound again
    assert_eq!(second[0]["ran"], json!([4, 5]), "{}", second[0]);
    assert_eq!(second[1]["state"], first[2]["state"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A state file whose values are malformed or hostile (the value
/// codec's bytes, or the metadata around them): the cell runs as it
/// would without a state, and the kernel neither crashes nor binds a
/// value larger than its memory. Each case: an array claiming 2^61
/// elements, an enum claiming 2^61 payload values, a class whose field
/// names outnumber its fields, a list nested 100,000 deep, a value name
/// with a NUL byte, and a byte range that overflows.
#[test]
fn notebook_state_rejects_hostile_values() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("pat_nb_hostile_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let w = |out: &mut Vec<u8>, x: i64| out.extend_from_slice(&x.to_le_bytes());
    let ws = |out: &mut Vec<u8>, s: &str| {
        out.extend_from_slice(&(s.len() as i64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    };
    // the runtime's tags (runtime/c/internal.h)
    let (tag_int, tag_none, tag_list, tag_class, tag_enum, tag_array) = (0, 4, 5, 6, 10, 37);
    let mut cases: Vec<(&str, Vec<u8>, serde_json::Value, serde_json::Value)> = Vec::new();
    let mut array = Vec::new();
    for x in [tag_array, 'f' as i64, 1, 1 << 61] {
        w(&mut array, x);
    }
    cases.push(("array", array, json!("v"), json!(0)));
    let mut en = Vec::new();
    w(&mut en, tag_enum);
    ws(&mut en, "Option");
    ws(&mut en, "Some");
    w(&mut en, (1 << 61) + 1);
    for _ in 0..4 {
        w(&mut en, tag_none);
    }
    cases.push(("enum", en, json!("v"), json!(0)));
    let mut class = Vec::new();
    w(&mut class, tag_class);
    ws(&mut class, "P");
    ws(&mut class, "a,b,c");
    ws(&mut class, "i");
    w(&mut class, 1);
    w(&mut class, 7);
    cases.push(("class", class, json!("v"), json!(0)));
    let mut deep = Vec::new();
    for _ in 0..100_000 {
        w(&mut deep, tag_list);
        w(&mut deep, 'b' as i64);
        w(&mut deep, 1);
    }
    w(&mut deep, tag_int);
    w(&mut deep, 1);
    cases.push(("deep", deep, json!("v"), json!(0)));
    let mut one = Vec::new();
    w(&mut one, tag_int);
    w(&mut one, 5);
    cases.push(("nul name", one.clone(), json!("v\u{0}w"), json!(0)));
    cases.push(("range", one, json!("v"), json!(u64::MAX)));
    let mut requests = Vec::new();
    let mut whats = Vec::new();
    for (what, blob, name, at) in cases {
        let len = if at == json!(0) { json!(blob.len()) } else { json!(2) };
        let cell = json!({"source": "var v = 1\n", "restorable": true, "reads": [], "binds": ["v"], "mutates": [], "values": [{"name": name, "at": at, "len": len}], "output": "", "ms": 0.0});
        let meta = json!({"cells": [cell], "summaries": {}}).to_string();
        let mut file = b"PATNB01\n".to_vec();
        file.extend_from_slice(&(meta.len() as u64).to_le_bytes());
        file.extend_from_slice(meta.as_bytes());
        file.extend_from_slice(&blob);
        let path = dir.join(format!("{}.state", what.replace(' ', "_")));
        std::fs::write(&path, file).unwrap();
        let path = path.to_string_lossy().to_string();
        requests.push(json!({"op": "open_state", "path": path, "cells": ["var v = 1\n"]}));
        requests.push(json!({"op": "state"}));
        whats.push(what);
    }
    let answers = kernel_session(&requests);
    for (k, what) in whats.iter().enumerate() {
        assert_eq!(answers[2 * k]["ran"], json!([0]), "{}: {}", what, answers[2 * k]);
        assert!(answers[2 * k + 1]["state"].to_string().contains("\"v\""), "{}: {}", what, answers[2 * k + 1]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A spawned task whose function returns none, joined: its outcome is
/// `Ok` of a null payload, which the runtime read as a future (a
/// segfault in every compiled mode); in the JIT and a release build.
#[test]
fn a_joined_task_returning_none() {
    let dir = std::env::temp_dir().join(format!("pat_task_none_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let src = r#""""Tasks that return none."""

def __work(n: Atomic):
    """Count.

    n: the counter.
    """
    n.add(1)

def main():
    """Spawn and join."""
    var n = Atomic(0)
    var t = spawn __work(n.clone())
    t.join()
    var u = spawn __work(n.clone())
    u.join()
    print(n.load())
"#;
    let file = dir.join("none.pat");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pat")).arg("run").arg(&file).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2\n", "{}", String::from_utf8_lossy(&out.stderr));
    let app = dir.join("app");
    let _ = std::fs::create_dir_all(&app);
    std::fs::write(app.join("pat.toml"), "[package]\nname = \"noneapp\"\nentry = \"main.pat\"\n").unwrap();
    std::fs::write(app.join("main.pat"), src).unwrap();
    let b = Command::new(env!("CARGO_BIN_EXE_pat")).arg("build").arg("--release").current_dir(&app).output().unwrap();
    assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
    let out = Command::new(app.join("target/release/noneapp")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2\n", "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.pty: a shell on a pseudo-terminal (the size it reads, a resize
/// and its SIGWINCH, a hangup and the status kept, a hangup ending the reads
/// while a job of the shell holds the terminal, a wait after a hangup
/// dropping what the program still writes, a terminal it controls, its working directory and
/// environment), a long output read to the end, ^C typed reaching the
/// program as SIGINT, exit statuses, a program that does not exist; in
/// the JIT and in a release build.
#[test]
#[cfg_attr(windows, ignore = "std.pty: not supported on Windows yet")]
fn std_pty_runs_a_program_on_a_terminal() {
    let dir = std::env::temp_dir().join(format!("pat_pty_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let src = r#""""A program on a pty."""

from std.pty import start_pty, Pty
from std.time import perf_counter

async def until(p: Pty, mark: str) -> str throws IoError:
    """Read until the text holds a mark (or the end).

    p: the pty.
    mark: the mark.
    returns: the text.
    throws IoError: a read failed.
    """
    var got = ""
    while not got.contains(mark):
        var s = await p.read(4096)
        if s == "":
            return got
        got = got + s
    return got

async def run() throws IoError:
    """Drive the programs.

    throws IoError: a read failed.
    """
    var p = start_pty(["sh"], 100, 30, "/", {"PS1": "$ ", "PAT_PTY": "x"})?
    await p.write("stty size; tty -s && echo T''TY; pwd; echo V-$PAT_PTY-\n")
    var t = await until(p, "V-x-")
    print(t.contains("30 100"), t.contains("TTY\r\n"), t.contains("\r\n/\r\n"))
    await p.write("exit 7\n")
    await until(p, "never")
    print(p.wait())
    var q = start_pty(["sh", "-c", "i=0; while [ $i -lt 2000 ]; do echo 0123456789012345678901234567890123456789; i=$((i+1)); done; echo END"])?
    var big = await q.read_bytes(1)
    while true:
        var b = await q.read_bytes(65536)
        if len(b) == 0:
            break
        big.extend(b)
    print(len(big), q.wait())
    var w = start_pty(["sh", "-c", "trap 'stty size; echo SEEN' WINCH; echo READY; while :; do sleep 0.1; done"], 100, 30)?
    await until(w, "READY")
    w.resize(120, 40)?
    t = await until(w, "SEEN")
    print(t.contains("40 120"))
    w.hangup()
    print(w.wait(), w.wait(), w.poll())
    var j = start_pty(["sh", "-c", "set -m; sleep 8 & echo READY; wait"])?
    await until(j, "READY")
    var t0 = perf_counter()
    j.hangup()
    await until(j, "never")
    print("ended", j.wait(), perf_counter() - t0 < 4.0)
    var o = start_pty(["sh", "-c", "trap 'i=0; while [ $i -lt 20000 ]; do echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; i=$((i+1)); done; exit 3' HUP; echo READY; while :; do sleep 0.1; done"])?
    await until(o, "READY")
    o.hangup()
    print("drained", o.wait())
    var c = start_pty(["sh", "-c", "trap 'echo GOT-INT; exit 5' INT; echo READY; while :; do sleep 0.1; done"])?
    await until(c, "READY")
    await c.write("\x03")
    t = await until(c, "GOT-INT")
    print(t.contains("GOT-INT"), c.wait())
    match start_pty(["pat-no-such-program"]):
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())

def main() throws IoError:
    """Run them.

    throws IoError: a read failed.
    """
    block_on(run())
"#;
    let want = "true true true\n7\n84005 0\ntrue\n129 129 Some(129)\nended 129 true\ndrained 3\ntrue 5\nstart pat-no-such-program: No such file or directory (os error 2)\n";
    let file = dir.join("pty.pat");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pat")).arg("run").arg(&file).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}", String::from_utf8_lossy(&out.stderr));
    let app = dir.join("app");
    let _ = std::fs::create_dir_all(&app);
    std::fs::write(app.join("pat.toml"), "[package]\nname = \"ptyapp\"\nentry = \"main.pat\"\n").unwrap();
    std::fs::write(app.join("main.pat"), src).unwrap();
    let b = Command::new(env!("CARGO_BIN_EXE_pat")).arg("build").arg("--release").current_dir(&app).output().unwrap();
    assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
    let out = Command::new(app.join("target/release/ptyapp")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.process: a program run to its end (its input, outputs, status),
/// a child in an exchange of lines, a program that does not exist, an
/// environment variable.
#[test]
fn std_process_runs_children() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_process_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let src = "\"\"\"Children.\"\"\"\n\nfrom std.process import start_process, run_process, env_var\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: a child failed.\n    \"\"\"\n    var r = run_process([\"sh\", \"-c\", \"read x; echo got:$x; echo oops >&2; exit 3\"], \"hello\\n\")?\n    print(r.status, r.out.trim(), r.err.trim())\n    var p = start_process([\"cat\"])?\n    p.send(\"one\\n\")?\n    print(p.stdout.read_line()?)\n    p.send(\"two\\n\")?\n    print(p.stdout.read_line()?)\n    print(p.wait())\n    print(env_var(\"PAT_TEST_VAR\"), env_var(\"PAT_NO_SUCH_VAR\"))\n    match start_process([\"pat-no-such-program\"]):\n        case Ok(_):\n            print(\"started\")\n        case Err(e):\n            print(e.message())\n";
    let file = dir.join("children.pat");
    std::fs::write(&file, src).unwrap();
    // the JIT, and the interpreter (std.process's pat module over the
    // runtime's C functions in the pat binary)
    for mode in [&["run"][..], &["run", "--interp"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(mode).arg(&file).env("PAT_TEST_VAR", "yes").output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            here("3 got:hello oops\none\ntwo\n0\nSome(yes) None\nstart pat-no-such-program: No such file or directory (os error 2)\n"),
            "{:?}: {}",
            mode,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A build compiles the methods some attribute names, the methods the
/// runtime calls by name, and what a kept method calls: a method called
/// by nothing (and one called only by it) is left out of the LLVM IR,
/// and the program prints the same in every mode.
#[test]
fn unreached_methods_are_not_compiled() {
    let dir = std::env::temp_dir().join(format!("pat_cli_prune_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/prune/methods.pat")).unwrap();
    std::fs::write(dir.join("m.pat"), src).unwrap();
    let want = "Tally(7)\n10\na\ndrop a\nOops(msg = it failed)\n";
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let ir = std::fs::read_to_string(dir.join("rel.ll")).unwrap();
    for kept in ["Tally__add", "Tally__scaled", "Tally__fmt", "Countdown__next", "Res__drop", "Oops__message"] {
        assert!(ir.contains(kept), "{} is not compiled", kept);
    }
    for gone in ["Tally__unused", "Tally__unused_too"] {
        assert!(!ir.contains(gone), "{} is compiled", gone);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Classes of one, two and many fields, scalar and boxed
/// (tests/data/classes/fields.pat): the compiled code reads and writes a
/// field at its slot's constant offset from the box, the runtime finds
/// it by name (printing an instance, a clone); every mode prints what
/// the interpreter prints.
#[test]
fn class_field_slots_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fields_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/classes/fields.pat")).unwrap();
    std::fs::write(dir.join("f.pat"), src).unwrap();
    let many = |a: i64, c: bool, i: &str, j: i64, l: i64| {
        format!("Many(a = {}, b = 1.0, c = {}, d = z, e = m!!, f = 206, g = -601, h = 2.25, i = [{}], j = One(n = {}), k = Two(name = p, w = 2.0), l = {})", a, c, i, j, l)
    };
    let mut want = String::from("42 One(n = 42)\ntwo 2.5 Two(name = two, w = 2.5)\n");
    for (a, c, i, j, l) in [(2, false, "0, 1, 2", 20, 22), (3, true, "1, 2, 3", 21, 24), (4, false, "2, 3, 4", 22, 26)] {
        want += &format!("{} 1.0 {} z m!! 206 -601 2.25 [{}] {} p 2.0 {}\n{}\n", a, c, i, j, l, many(a, c, i, j, l));
    }
    want += &format!("99 5 2.0 -1.0 {}\n", many(4, false, "2, 3, 4", 22, 5).replace("w = 2.0", "w = -1.0"));
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Loops over lists of ints and floats that the compiled modes version
/// (tests/data/versioning/lists.pat: reads, stores, augmented stores,
/// scaled and offset indices) print what the interpreter prints, and so
/// do those that must run as written (an index counting from the end, a
/// list grown in the loop, a read past the end and its panic); the
/// release build's accesses are unchecked.
#[test]
fn list_loops_versioned_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_vlists_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/versioning/lists.pat")).unwrap();
    std::fs::write(dir.join("v.pat"), src).unwrap();
    let want = "1499.75\n0.0 4.625 7702.515625\n-15 15 12\n15\n44910\n9 [4, 5, 0, 1, 2]\n";
    let werr = "panic: IndexError: list index out of bounds\n";
    for args in [&["run", "v.pat"][..], &["run", "--interp", "v.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok, "{:?}", args);
        assert_eq!((out.as_str(), err.as_str()), (want, werr), "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["v.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()), (want, werr), "{}", bin);
    }
    assert!(std::fs::read_to_string(dir.join("rel.ll")).unwrap().contains("__list_uget"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Loops over lists of ints and floats indexed where the loop variable
/// does not say (tests/data/versioning/gathers.pat: a gather sum, reads,
/// stores and augmented stores at indices read from another list, some
/// from the end, an index computed, and a read past the end and its
/// panic) print what the interpreter prints; the release build tests
/// each list's storage before the loop and each index against the
/// length read there (`__list_cget`, `__list_cset`).
#[test]
fn list_gathers_versioned_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_vgathers_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/versioning/gathers.pat")).unwrap();
    std::fs::write(dir.join("g.pat"), src).unwrap();
    let want = "287.0\n23\n[7.0, 9.0, 11.0, 5.0, 3.0]\n[2, 1, 1, 1, 1, 3]\n93\n";
    let werr = "panic: IndexError: list index out of bounds\n";
    for args in [&["run", "g.pat"][..], &["run", "--interp", "g.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok, "{:?}", args);
        assert_eq!((out.as_str(), err.as_str()), (want, werr), "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["g.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()), (want, werr), "{}", bin);
    }
    let ll = std::fs::read_to_string(dir.join("rel.ll")).unwrap();
    assert!(ll.contains("__list_cget") && ll.contains("__list_cset"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `xs.sort()` and `sorted(xs)` on lists of the scalar types (the
/// compiled modes sort the values themselves, the interpreter its own
/// way), of strings and of class instances (through `<`): ints with
/// duplicates and negatives, floats with NaNs and zeros of both signs
/// (their order shows), the fixed-width types, lengths around the runs
/// of 16, sorted and reversed input. Every mode prints what the
/// interpreter prints.
#[test]
fn list_sort_scalars_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_sortscalars_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sorting/scalars.pat")).unwrap();
    std::fs::write(dir.join("s.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "s.pat"]);
    assert!(ok, "{}", err);
    // what the program prints is checked, not only equal across modes
    for line in [
        "ints4097 4097 -50 0 49 true 62783541 999999700 true\n",
        "floats1000 1000 -inf 124.875 63 true true 249.5496192114227 true\n",
        "[-3.0, 0.0, -0.0, -0.0, 0.0, -0.0, 0.0, -0.0, 0.0, 3.0, nan, nan]\n",
        "[-1.0, 0.0, -0.0, -0.0, 0.0, 2.5, inf, nan]\n",
        "[apple, apple, banana, cherry, fig, fig, kiwi, pear]\n",
        "recs 500 true 349819988\n",
        "[c, b, a] [3, 2, 1] [-1.0, 2.5, nan]\n",
    ] {
        assert!(want.contains(line), "{}", line);
    }
    let (ok, out, err) = pat(&dir, &["run", "s.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["s.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    assert!(std::fs::read_to_string(dir.join("rel.ll")).unwrap().contains("__sort_values"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// List elements read only for a field or an index
/// (tests/data/borrowing/elements.pat): fields read, written and
/// augmented through `ps[i]` (from the end too), a string field written
/// from itself, lists in fields, lists of lists read and stored, rows of
/// a field's list through `self`, a module-level list, an Arc and a
/// guard; and the shapes the compiled modes hold the element for: a
/// value or an index that replaces or removes it, a stored field whose
/// old value says when it goes, an element with a `drop` held to the end
/// of its block, a `@copy` class. Every mode prints what the interpreter
/// prints, up to the last read's IndexError (from the end, out of
/// range); the release build reads them borrowed (`__list_box_at`).
/// tests/data/borrowing/drops.pat: a store (a field of an element, of a
/// dict's value, of a field's; an element of a list in a list; a dict's
/// value) whose old value empties what holds the receiver: the receiver
/// and the new value go after the store, each once, in every mode (the
/// interpreter held neither, and dropped no new value of a receiver that
/// died during the store).
#[test]
fn list_elements_borrowed_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_borrowed_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    for f in ["elements.pat", "drops.pat"] {
        std::fs::write(dir.join(f), std::fs::read_to_string(data.join(f)).unwrap()).unwrap();
    }
    let (ok, want, werr) = pat(&dir, &["run", "--interp", "elements.pat"]);
    assert!(!ok);
    assert_eq!(werr, "panic: IndexError: list index out of bounds\n");
    // what the program prints is checked, not only equal across modes
    for line in [
        "10.75 21.5 p0\n",
        "p1! p2/0.5\n",
        "[2, 20, 11] 11 3 2\n",
        "p100 1.5\n4 p4\np100 [100, 101, 102]\n",
        "[[0, 1, 2, 3], [10, 11, 12, 13], [20, 22, 22, 23]] 4 22\n",
        "31.0 7.5 10\n3.0 3.0 2\n42 a\ndrop a\n1 b\n",
        "after pop 0\nres 2 goes\nafter pop 1\nres 21 goes\n0\n5.0 5.0\n2.0 p1 4\n5.25 3\n",
    ] {
        assert!(want.contains(line), "{:?} not in {}", line, want);
    }
    let (ok, out, err) = pat(&dir, &["run", "elements.pat"]);
    assert!(!ok);
    assert_eq!((out.as_str(), err.as_str()), (want.as_str(), werr.as_str()), "jit");
    let (ok, drops, err) = pat(&dir, &["run", "--interp", "drops.pat"]);
    assert!(ok, "{}", err);
    // what the program prints is checked, not only equal across modes
    for line in [
        "drop a\ncleared pool 0\ndrop b\n0\n",
        "drop ra\ncleared reg 0\ndrop rb\n0\n",
        "drop ha\ncleared holders 0\ndrop hb\n0\n",
        "drop la\ncleared rows 0\ndrop lx\ndrop lb\n0\n",
        "drop da\ncleared table 0\ndrop db\n0\n",
        "drop t\ndrop t2\nend\n",
    ] {
        assert!(drops.contains(line), "{:?} not in {}", line, drops);
    }
    let (ok, out, err) = pat(&dir, &["run", "drops.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, drops, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["elements.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()), (want.as_str(), werr.as_str()), "{}", bin);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["drops.pat", "-o", "d"]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("d")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), drops, "{}", bin);
    }
    assert!(std::fs::read_to_string(dir.join("rel.ll")).unwrap().contains("@__list_box_at("));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run `file` (copied from tests/data/borrowing into a directory of its
/// own, `tag`) in the four process modes: `pat run --interp`, `pat run`,
/// a dev build, a release build. Each must succeed; the stdouts, by mode.
fn borrowing_in_four_modes(tag: &str, file: &str) -> Vec<(&'static str, String)> {
    let dir = std::env::temp_dir().join(format!("pat_cli_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join(file), std::fs::read_to_string(data.join(file)).unwrap()).unwrap();
    let mut outs = Vec::new();
    for (mode, args) in [("interp", &["run", "--interp", file][..]), ("jit", &["run", file][..])] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{}: {}", mode, err);
        outs.push((mode, out));
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}: {}", bin, String::from_utf8_lossy(&run.stderr));
        outs.push((bin, String::from_utf8_lossy(&run.stdout).into_owned()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    outs
}

/// tests/data/borrowing/ptr_containers.pat: a list, a dict, a tuple, an
/// Option and a class hold a `ptr` as a bare address: no reference is
/// counted in the memory it points to (a storage kind of its own), which
/// keeps its values and may be freed while the container lives.
#[test]
fn containers_leave_a_pointers_memory_alone_in_every_mode() {
    let outs = borrowing_in_four_modes("ptr_containers", "ptr_containers.pat");
    let want = &outs[0].1;
    assert_eq!(want.matches("p 100 101 102 103\nq 7 8 9 10\n").count(), 2, "{}", want);
    assert!(want.ends_with("245890\n"), "{}", want);
    for (mode, out) in &outs {
        assert_eq!(out, want, "{}", mode);
    }
}

/// tests/data/borrowing/arcs.pat: the value an `Arc` or an `Rc` holds
/// is dropped when its last handle lets go — at a scope's end, at
/// `del`, with the second of two handles, with the last guard of a
/// lock whose box is gone, with the list, the class, the task (when
/// its call ends, before the join returns) or the channel holding the
/// handle. Every mode prints the same text (the
/// interpreter dropped none of them).
#[test]
fn arc_holders_drop_in_every_mode() {
    let want = [
        "scope_end: end", "  drop 1", "scope_end returned", "  drop 2", "one_value: after del",
        "cloned: after del arc", "  drop 3", "cloned: after del other",
        "rc_cloned: after del rc", "  drop 4", "rc_cloned: after del other",
        "locked: key 5", "locked: after del arc, guard live", "  drop 5", "locked: after del guard",
        "  drop 6", "in_list: after del", "  drop 7", "in_field: after del", "  drop 8", "moved_in: after del",
        "task_holds: after del arc", "  drop 9", "task_holds: joined 9", "task_holds: end",
        "chan_holds: after del arc", "  drop 10", "chan_holds: after del c", "main: end", "",
    ]
    .join("\n");
    for (mode, out) in borrowing_in_four_modes("arcs", "arcs.pat") {
        assert_eq!(out, want, "{}", mode);
    }
}

/// tests/data/borrowing/moves.pat: a named local given to an `own`
/// parameter or receiver, to `Arc(...)`, a constructor, `Some`, a
/// container literal, `append`/`insert`/`extend`/`send`, a field, an
/// element or a dict's key is moved there, as `move` moves it: its value
/// is dropped when its new owner lets go (at the callee's end, at the
/// holder's `del`), not at the end of the binding's scope. The file also
/// holds what a move must leave as it is: borrows of the value (a
/// parameter, `x = y`, a field, a `case` binding, a lambda's capture),
/// a move on one path only, a loop that binds the name again, a raise
/// in the callee (propagated, caught), a move in a `try` body (the
/// compiled modes lift it into a function), a generator, a
/// module-level binding (the module keeps it). A local given to a
/// spawned call goes to the task: it drops when the task's call ends,
/// before the join returns. The four modes print the same text, the
/// expected one.
#[test]
fn moved_locals_drop_with_their_new_owner_in_every_mode() {
    let want = [
        "  in take1 80", "top: after take1", "  in take 1", "  drop 1", "d1: after take", "d1 returned",
        "  in take 1", "  drop 2", "d2: after take", "d2 returned", "  in take1 3", "  drop 3",
        "d3: after take1", "d3 returned", "  drop 4", "e1: after del arc", "e1 returned", "  drop 5",
        "e2: after del arc", "e2 returned", "  drop 60", "  drop 6", "f1: after del xs", "f1 returned",
        "  drop 7", "f2: after del b", "f2 returned", "  drop 8", "f3: after del z", "f3 returned",
        "borrowed_param: read 2 21", "  in take 2", "  drop 10", "  drop 11", "borrowed_param: after take", "alias: read 12",
        "  in take1 12", "alias: after take1", "  drop 12", "field_alias: read 13", "field_alias: after del b", "  drop 13",
        "case_binding: read 14", "case_binding: end", "  drop 14", "var_param_store: after put 2", "  drop 16", "  drop 17",
        "var_param_store: after del xs", "  drop 18", "var_param_assign: after replace 19", "  drop 19", "var_param_assign: after del slot", "  in take 1",
        "  drop 20", "one_path: after if true", "one_path: after if false", "  drop 20", "  in take1 21", "  drop 21",
        "  in take1 22", "  drop 22", "loop_rebinds: after loop", "  drop 23", "  in take_raise 50", "  drop 50",
        "propagates: caught", "  in take_raise 24", "  drop 24", "raised_in_callee: caught", "raised_in_callee: end", "moved_in_try: moved 51",
        "  drop 51", "moved_in_try: end", "  consume 26", "  drop 26", "own_self: after consume", "match_move_self: opened 27",
        "  drop 27", "match_move_self: after del", "lambda_capture: call 28", "  in take1 28", "lambda_capture: after take1", "  drop 28",
        "  drop 29", "spawn_own: joined 29", "spawn_own: after join", "  drop 30", "spawn_own_move: joined 30", "spawn_own_move: after join",
        "generator_own: key 31", "generator_own: key 32", "  drop 31", "  drop 32", "generator_own: after loop", "generator_body: box 70",
        "  drop 70", "generator_body: box 71", "  drop 71", "generator_body: after loop", "moved_to_name: read 52", "moved_to_name: after del z",
        "  drop 52", "  drop 33", "returned: after del", "  drop 34", "  drop 35", "list_literal: after del",
        "  drop 36", "  drop 37", "tuple_literal: after del", "  drop 38", "dict_literal: after del", "  drop 39",
        "some: after del", "  drop 40", "dict_store: after del", "  drop 42", "  drop 41", "field_store: after del",
        "  drop 44", "  drop 43", "index_store: after del", "extended: after extend 2", "  drop 46", "  drop 45",
        "extended: after del", "  drop 47", "  drop 48", "inserted: after del", "sent: after send", "sent: received 49",
        "sent: end", "  drop 49", "main: top 80", "main: end",
        "",
    ]
    .join("\n");
    for (mode, out) in borrowing_in_four_modes("moves", "moves.pat") {
        assert_eq!(out, want, "{}", mode);
    }
}

/// tests/data/borrowing/unwind.pat: an `own` parameter is dropped when the
/// callee's body ends unless it is handed on to another callee (fixed
/// bug: it was dropped at the end of the outer call), and the arguments
/// evaluated before one that raises are dropped during the unwinding,
/// whether the error is caught in the same function or propagated
/// (fixed bug: they were never dropped). The four modes print the same
/// text, the expected one.
#[test]
fn drops_follow_their_owner_on_every_call_path_in_every_mode() {
    let want = [
        "  in take 1", "drop 4", "  pass_on: after take", "after pass_on",
        "drop 1", "caught: named", "caught: end",
        "drop 2", "main: caught propagated",
        "drop 3", "main: caught temporary",
        "end", "",
    ]
    .join("\n");
    for (mode, out) in borrowing_in_four_modes("unwind", "unwind.pat") {
        assert_eq!(out, want, "{}", mode);
    }
}

/// tests/data/borrowing/move_lambda.pat: a `move lambda` captures by value
/// (fixed bug: `move lambda` was a parse error): the captured value is
/// dropped with the closure at the end of its scope. The four modes print
/// the same text, the expected one.
#[test]
fn a_move_lambda_drops_what_it_captured_in_every_mode() {
    let want = ["call 1", "end of moved_out", "drop 1", "moved_out returned", ""].join("\n");
    for (mode, out) in borrowing_in_four_modes("movelambda", "move_lambda.pat") {
        assert_eq!(out, want, "{}", mode);
    }
}

/// tests/data/borrowing/panic.pat: a panic unwinds — `drop` runs for every
/// owned value in scope before the panic is reported (fixed bug: the
/// compiled modes ran no drop). Every mode prints the drop, then the same
/// panic, and fails.
#[test]
fn a_panic_runs_the_drops_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_panicdrop_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("panic.pat"), std::fs::read_to_string(data.join("panic.pat")).unwrap()).unwrap();
    let (ok, want, werr) = pat(&dir, &["run", "--interp", "panic.pat"]);
    assert!(!ok);
    assert_eq!(want, "before the panic\ndrop 1\n");
    assert_eq!(werr, "panic: IndexError: list index out of bounds\n");
    let (ok, out, err) = pat(&dir, &["run", "panic.pat"]);
    assert!(!ok);
    assert_eq!((out.as_str(), err.as_str()), (want.as_str(), werr.as_str()), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["panic.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(!run.status.success(), "{}", bin);
        assert_eq!(
            (String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (want.as_str(), werr.as_str()),
            "{}", bin
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/panic_holders.pat: a panic runs the `drop` of
/// every value in scope that can run one, whatever holds it (the value,
/// a list, a dict's values, a tuple, an Option, a class's field, an
/// enum's payload, a lambda's and a `move lambda`'s captures, an Arc, an
/// `own` parameter, a generic function's `T`, a generator's body, a
/// task's body, a recursive type, beside a lock's guard), the last bound
/// first and once (a scope that ended dropped its values then). Each
/// case is a run: every mode prints the interpreter's text and panic,
/// and fails. A panic frame is registered only where a `drop` can run:
/// in the LLVM text, the functions of plain values call no frame
/// function, those holding one of the cases' values push a frame.
#[test]
fn a_panic_drops_what_every_holder_holds_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_panicholders_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("holders.pat"), std::fs::read_to_string(data.join("panic_holders.pat")).unwrap()).unwrap();
    let cases: [(&str, &[&str]); 18] = [
        ("direct", &["panic in direct 2 12", "drop 1"]),
        ("list", &["panic in list 2 10", "drop 2"]),
        ("dict", &["panic in dict 2 10", "drop 3"]),
        ("tuple", &["panic in tuple 2 11", "drop 4"]),
        ("option", &["panic in option 2 12", "drop 5"]),
        ("field", &["panic in field 2 11", "drop 6"]),
        ("enum", &["panic in enum 2 10", "drop 7"]),
        ("lambda", &["lambda reads 8", "panic in lambda 2 12", "drop 8"]),
        ("move_lambda", &["move lambda reads 9", "panic in move lambda 2 17", "drop 9"]),
        ("arc", &["panic in arc 2 9", "drop 10"]),
        ("guard", &["guard holds 11", "panic in guard 2 11", "drop 11"]),
        ("own", &["taker has 12 12", "panic in own 2 9", "drop 12"]),
        ("generic", &["panic in generic 2 13", "drop 13"]),
        ("generator", &["generator gave 14", "panic in generator 2 15", "drop 14", "drop 15"]),
        ("task", &["panic in task 2 10", "drop 16", "drop 17"]),
        ("recursive", &["panic in recursive 2 15", "drop 18"]),
        ("order", &["drop 21", "panic in order 2 11", "drop 25", "drop 22", "drop 20", "drop 19"]),
        ("ended", &["in the if 26", "drop 26", "drop 27", "drop 28", "panic in ended 2 11", "drop 29"]),
    ];
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["holders.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    }
    for (case, lines) in cases {
        let want = format!("{}\n", lines.join("\n"));
        let wanterr = format!("panic: {}\n", case.replace('_', " "));
        let (ok, out, err) = pat(&dir, &["run", "--interp", "holders.pat", case]);
        assert!(!ok, "interp {}", case);
        assert_eq!((out.as_str(), err.as_str()), (want.as_str(), wanterr.as_str()), "interp {}", case);
        let (ok, out, err) = pat(&dir, &["run", "holders.pat", case]);
        assert!(!ok, "jit {}", case);
        assert_eq!((out.as_str(), err.as_str()), (want.as_str(), wanterr.as_str()), "jit {}", case);
        for bin in ["dev", "rel"] {
            let run = Command::new(dir.join(bin)).arg(case).output().unwrap();
            assert!(!run.status.success(), "{} {}", bin, case);
            assert_eq!(
                (String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
                (want.as_str(), wanterr.as_str()),
                "{} {}",
                bin,
                case
            );
        }
    }
    // the release build's LLVM text: which functions push a panic frame
    let ll = std::fs::read_to_string(dir.join("rel.ll")).unwrap();
    let mut pushes: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut current = String::new();
    for line in ll.lines() {
        if let Some(rest) = line.strip_prefix("define ") {
            current = rest.split('@').nth(1).and_then(|s| s.split('(').next()).unwrap_or("").to_string();
            pushes.insert(current.clone(), false);
        } else if line.contains("call void @pat_frame_push(") {
            pushes.insert(current.clone(), true);
        }
    }
    let frame = |f: &str| *pushes.get(&format!("{}$pat", f)).or_else(|| pushes.get(f)).unwrap_or_else(|| panic!("no function {}", f));
    for f in ["boom", "plain_kinds", "pat_user_main", "own_param"] {
        assert!(!frame(f), "{} holds plain values only: no frame", f);
    }
    for f in [
        "direct", "in_list", "in_dict", "in_tuple", "in_option", "in_field", "in_enum", "make_reader", "in_lambda",
        "in_move_lambda", "in_arc", "beside_guard", "taker", "generic", "hold__Res", "in_generator", "worker", "in_task",
        "recursive_types", "order", "ended",
    ] {
        assert!(frame(f), "{} holds a value with a drop: a frame", f);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/panic_temps.pat: a panic drops the temporaries of
/// the statement being evaluated (ISSUES #85), each once, the last
/// evaluated first, after the called function's own values and before the
/// caller's locals: a call's arguments (borrowed, `own`, held by a class, a
/// list, an Option, an enum, a tuple, a closure), its receiver, a
/// constructor's and a literal's elements when a later one panics, an
/// f-string's and `print`'s parts, a part read out of a place or of
/// a temporary, a `var` argument the callee gave a new value, a raise
/// caught before a panic, a task's. Each case is a run: every mode prints
/// the same text and panic. In the LLVM text, a function whose temporaries
/// are plain values calls no frame function.
#[test]
fn a_panic_drops_the_temporaries_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_panictemps_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::copy(data.join("panic_temps.pat"), dir.join("temps.pat")).unwrap();
    // (case, the lines printed, the panic: none when it ends normally)
    let cases = [
        ("one", "in 1; drop 1; drop 100", "one"),
        ("temps_only", "plain 6; in 1; drop 1; drop 100", "one"),
        ("two", "in 1 2; drop 2; drop 1; drop 100", "two"),
        ("three", "in 1 2 3; drop 2; drop 3; drop 1; drop 100", "three"),
        ("owns", "in 1; drop 1; drop 100", "owns"),
        ("owns_two", "in 1 2; drop 2; drop 1; drop 100", "owns two"),
        ("nested", "drop 2; drop 1; drop 100", "nested"),
        ("inner_done", "drop 2; in 1 3; drop 3; drop 1; drop 100", "two"),
        ("later_arg", "drop 1; drop 100", "bad"),
        ("later_own", "drop 1; drop 100", "bad"),
        ("receiver", "drop 1; drop 100", "IndexError: list index out of bounds"),
        ("receiver_arg", "drop 2; drop 1; drop 100", "IndexError: list index out of bounds"),
        ("receiver_own", "drop 1; drop 2; drop 100", "IndexError: list index out of bounds"),
        ("receiver_later", "drop 1; drop 100", "bad"),
        ("receiver_field", "drop 1; drop 2; drop 100", "IndexError: list index out of bounds"),
        ("constructor", "drop 1; drop 100", "bad"),
        ("constructor_nested", "drop 2; drop 1; drop 100", "nested"),
        ("fstring", "drop 1; drop 100", "IndexError: list index out of bounds"),
        ("fstring_later", "drop 1; drop 2; drop 100", "nested"),
        ("fstring_fmt", "drop 1; drop -2; drop 100", "fmt"),
        ("print_later", "drop 1; drop 100", "bad"),
        ("print_fmt", "drop 1; drop -2; drop 100", "fmt"),
        ("str_fmt", "drop -1; drop 100", "fmt"),
        ("holder", "drop 1; drop 100", "held 1"),
        ("list", "drop 1; drop 2; drop 100", "listed 2"),
        ("list_later", "drop 1; drop 100", "bad"),
        ("tuple_later", "drop 1; drop 100", "bad"),
        ("dict_later", "drop 1; drop 100", "bad"),
        ("option", "drop 1; drop 100", "maybe"),
        ("enum", "drop 1; drop 100", "shaped"),
        ("generic", "drop 1; drop 100", "generic"),
        ("generic_list", "drop 1; drop 100", "generic"),
        ("lambda", "drop 1; drop 100", "IndexError: list index out of bounds"),
        ("operand", "drop 1; drop 2; drop 3; drop 100", "nested"),
        ("loop", "drop 0; drop 1; in 11; drop 11; drop 100", "one"),
        ("condition", "drop 1; drop 2; drop 100", "nested"),
        ("raise_then_panic", "drop 1; caught; in 2; drop 2; drop 100", "one"),
        ("in_try", "in 1; drop 1; drop 100", "one"),
        ("append", "drop 2; drop 1; drop 100", "nested"),
        ("local_after", "in 1 2; drop 2; drop 1; drop 100", "two"),
        ("moved", "in 2 1 3; drop 1; drop 3; drop 2; drop 100", "three"),
        ("field", "in 1; drop 1; drop 100", "one"),
        ("field_of_temp", "in 1; drop 1; drop 100", "one"),
        ("element", "in 2 3; drop 3; drop 1; drop 2; drop 100", "two"),
        ("element_of_temp", "drop 1; in 2; drop 2; drop 100", "one"),
        ("bad_index", "drop 1; drop 2; drop 100", "IndexError: list index out of bounds"),
        ("set_bad_index", "drop 2; drop 1; drop 100", "IndexError: list index out of bounds"),
        ("set_field", "drop 3; drop 1; drop 100", "nested"),
        ("var_receiver", "bump 11; drop 11; drop 100", "IndexError: list index out of bounds"),
        ("var_element", "drop 11; drop 1; drop 2; drop 100", "set"),
        ("var_field", "drop 11; drop 1; drop 100", "set"),
        ("var_shape", "drop 9; drop 1; drop 100", "set shape"),
        ("list_two", "drop 2; drop 1; drop 100", "bad"),
        ("dict_two", "drop 2; drop 1; drop 100", "bad"),
        ("enum_later", "drop 2; drop 1; drop 3; drop 100", "bad"),
        ("tuple_arg", "drop 1; drop 100", "generic"),
        ("closure", "drop 1; drop 100", "IndexError: list index out of bounds"),
        ("compare", "drop 1; drop 2; drop 3; drop 100", "nested"),
        ("contains", "drop 1; drop 2; drop 100", "nested"),
        ("cond", "in 1; drop 1; drop 100", "one"),
        ("task", "drop 1; drop 100", "nested"),
        ("raise_later", "drop 2; drop 1; caught; in 3 4; drop 4; drop 3; drop 100", "two"),
        ("raise_second", "drop 2; drop 3; drop 1; caught; drop 100", ""),
        ("return", "drop 1; drop 100", "nested"),
    ];
    // where the C compiler has it, a build with AddressSanitizer too: a
    // value released twice fails its run
    std::fs::write(dir.join("probe.c"), "int main(void) { return 0; }\n").unwrap();
    let san = Command::new(patc::codegen::host_cc()).args(["-fsanitize=address", "probe.c", "-o", "probe"]).current_dir(&dir).output().is_ok_and(|o| o.status.success())
        && Command::new(dir.join("probe")).output().is_ok_and(|o| o.status.success());
    let bins: &[&str] = if san { &["dev", "rel", "san"] } else { &["dev", "rel"] };
    let build = |src: &str, out: &str, bin: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_patc"));
        c.args([src, "-o", out]).current_dir(&dir);
        match bin {
            "rel" => c.arg("--release"),
            "san" => c.env("PAT_CFLAGS", "-fsanitize=address -g"),
            _ => &mut c,
        };
        let st = c.output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    };
    let run = |bin: &str, args: &[&str]| {
        let run = Command::new(dir.join(bin)).args(args).env("ASAN_OPTIONS", "detect_leaks=0").output().unwrap();
        (run.status.success(), String::from_utf8_lossy(&run.stdout).into_owned(), String::from_utf8_lossy(&run.stderr).into_owned())
    };
    for bin in bins {
        build("temps.pat", bin, bin);
    }
    for (case, lines, panic) in cases {
        let want = (panic.is_empty(), format!("{}\n", lines.replace("; ", "\n")), if panic.is_empty() { String::new() } else { format!("panic: {}\n", panic) });
        assert_eq!(pat(&dir, &["run", "--interp", "temps.pat", case]), want, "interp {}", case);
        assert_eq!(pat(&dir, &["run", "temps.pat", case]), want, "jit {}", case);
        for bin in bins {
            assert_eq!(run(bin, &[case]), want, "{} {}", bin, case);
        }
    }
    // tests/data/borrowing/own_receivers.pat: a receiver an `own self`
    // method takes is the method's to drop
    std::fs::copy(data.join("own_receivers.pat"), dir.join("receivers.pat")).unwrap();
    let want = (
        false,
        "drop 1\n1\ndrop 2\n2\ndrop 3\n3\ndrop 4\n4\np5!\ndrop 6\n6\ndrop 7\nValueError(\"one\")\ndrop 8\nValueError(\"bad 8\")\ndrop 9\n".to_string(),
        "panic: IndexError: list index out of bounds\n".to_string(),
    );
    assert_eq!(pat(&dir, &["run", "--interp", "receivers.pat"]), want, "interp");
    assert_eq!(pat(&dir, &["run", "receivers.pat"]), want, "jit");
    for bin in bins {
        let out = format!("own_{}", bin);
        build("receivers.pat", &out, bin);
        assert_eq!(run(&out, &[]), want, "{}", out);
    }
    // the functions of the release build's LLVM text that push a frame
    let ll = std::fs::read_to_string(dir.join("rel.ll")).unwrap();
    let body = |f: &str| {
        let at = ll.find(&format!("@{}$pat(", f)).and_then(|_| ll.lines().position(|l| l.starts_with("define ") && l.contains(&format!("@{}$pat(", f))));
        let at = at.unwrap_or_else(|| panic!("no function {}", f));
        ll.lines().skip(at).take_while(|l| *l != "}").collect::<Vec<_>>().join("\n")
    };
    for f in ["plain_temps", "plain", "panicker", "passes"] {
        assert!(!body(f).contains("@pat_frame_"), "{}: no temporary that can run a drop, no frame", f);
    }
    assert!(body("temps_only").contains("call void @pat_frame_push("), "temps_only holds a temporary with a drop: a frame");
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/pool/handles.pat: a task handle let go neither joined nor
/// detached where the checker cannot see it (a list, a tuple, a field,
/// an overwritten element, a value `pop` gave, a generic `T`, a list
/// cleared, a comprehension's list, a spawn_local future in a list)
/// panics, naming its spawn, in every mode; one let go while a raise or
/// a panic unwinds is detached.
#[test]
fn a_task_handle_dropped_unended_panics_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_taskhandles_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pool");
    std::fs::write(dir.join("handles.pat"), std::fs::read_to_string(data.join("handles.pat")).unwrap()).unwrap();
    let dropped = |line: usize| format!("panic: RuntimeError: the task spawned at handles.pat:{} was dropped without join() or detach()\n", line);
    // (case, ends normally, stdout, stderr)
    let cases: Vec<(&str, bool, &str, String)> = vec![
        ("list", false, "first 2\n", dropped(47)),
        ("ended", true, "joined 10\njoined 12\njoined 6\ndone ended\n", String::new()),
        ("raised", true, "caught ValueError(\"boom\")\ncaught again ValueError(\"boom\")\ndone raised\n", String::new()),
        ("panicked", false, "", "panic: IndexError: list index out of bounds\n".to_string()),
        ("tuple", false, "first 22\n", dropped(94)),
        ("field", false, "holder made\n", dropped(99)),
        ("overwritten", false, "", dropped(104)),
        ("popped", false, "", dropped(110)),
        ("generic", false, "", dropped(116)),
        ("local", false, "", "panic: RuntimeError: the future started by spawn_local at handles.pat:131 was dropped without await or detach()\n".to_string()),
        ("cleared", false, "first 40\n", dropped(140)),
        ("comprehension", false, "after the comprehension\n", dropped(148)),
    ];
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["handles.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    }
    for (case, ends, want, wanterr) in &cases {
        let (ok, out, err) = pat(&dir, &["run", "--interp", "handles.pat", case]);
        assert_eq!((ok, out.as_str(), err.as_str()), (*ends, *want, wanterr.as_str()), "interp {}", case);
        let (ok, out, err) = pat(&dir, &["run", "handles.pat", case]);
        assert_eq!((ok, out.as_str(), err.as_str()), (*ends, *want, wanterr.as_str()), "jit {}", case);
        for bin in ["dev", "rel"] {
            let run = Command::new(dir.join(bin)).arg(case).output().unwrap();
            assert_eq!(
                (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
                (*ends, *want, wanterr.as_str()),
                "{} {}",
                bin,
                case
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/lock_drops.pat: a value behind a lock drops
/// where its last holder lets go when the lock and its guard end in one
/// scope, and so does every value a second holder holds
/// besides its owner: a lock's box beside its guard (a mutex, an
/// RwLock's read and write guards, an Arc of a mutex), a guard returned,
/// stored in a class, in a class or a tuple or a list beside its box, a
/// lock held again after `del`, an inner block and `with`, tasks sharing
/// the box, a panic and a caught raise while the guard is held, a task
/// panicking with it, a channel's and an Arc's second handle, a
/// generator, a task's result, a closure's capture, a `spawn_local`
/// handle. Each case is a run: every mode prints the same lines.
#[test]
fn a_value_behind_a_lock_drops_with_its_last_holder_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_lockdrops_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("locks.pat"), std::fs::read_to_string(data.join("lock_drops.pat")).unwrap()).unwrap();
    // (case, stdout lines, the panic it ends with)
    let cases: [(&str, &[&str], &str); 28] = [
        ("mutex", &["locked 1", "end", "drop 1"], ""),
        ("rw_read", &["read 2", "end", "drop 2"], ""),
        ("rw_write", &["write 33", "end", "drop 33"], ""),
        ("arc_mutex", &["locked 4", "end", "drop 4"], ""),
        ("inner", &["locked 5", "end", "drop 5"], ""),
        ("returned", &["locked 6", "end", "drop 6"], ""),
        ("returned_alone", &["locked 7", "end", "drop 7"], ""),
        ("stored", &["held 8", "end", "drop 8"], ""),
        ("both", &["both 9", "end", "drop 9"], ""),
        ("both_only", &["both 10", "end", "drop 10"], ""),
        ("tuple_only", &["tuple 11", "end", "drop 11"], ""),
        ("list_guard", &["in list 12", "end", "drop 12"], ""),
        ("relock", &["first 13", "second 13", "third 13", "end", "drop 13"], ""),
        ("with_lock", &["with 14", "again 14", "end", "drop 14"], ""),
        ("tasks", &["total 315", "end", "drop 315"], ""),
        ("panic_after", &["locked 16", "drop 16"], "after the lock"),
        ("caught", &["locked 17", "drop 17", "caught ValueError(\"raised\")", "end"], ""),
        ("poison", &["task locked 18", "drop 18"], "in the task"),
        ("chan", &["queued 1", "end", "drop 19"], ""),
        ("arc_clone", &["arc 20", "end", "drop 20"], ""),
        ("generator", &["next Some(21)", "end", "drop 21"], ""),
        ("gen_guard", &["next Some(22)", "end", "drop 22"], ""),
        ("task_result", &["joined 23", "end", "drop 23"], ""),
        ("closure", &["closure 24", "end", "drop 24"], ""),
        ("closure_box", &["closure 25", "guard 25", "end", "drop 25"], ""),
        ("closure_guard", &["closure 26", "end", "drop 26"], ""),
        ("local", &["awaited 27", "drop 27", "27"], ""),
        ("awaited_task", &["awaited 28", "drop 28", "28"], ""),
    ];
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["locks.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    }
    for (case, lines, panic) in cases {
        let mut want = format!("{}\n", lines.join("\n"));
        let wanterr = if panic.is_empty() {
            want.push_str("main end\n");
            String::new()
        } else {
            format!("panic: {}\n", panic)
        };
        let (ok, out, err) = pat(&dir, &["run", "--interp", "locks.pat", case]);
        assert_eq!((ok, out.as_str(), err.as_str()), (panic.is_empty(), want.as_str(), wanterr.as_str()), "interp {}", case);
        let (ok, out, err) = pat(&dir, &["run", "locks.pat", case]);
        assert_eq!((ok, out.as_str(), err.as_str()), (panic.is_empty(), want.as_str(), wanterr.as_str()), "jit {}", case);
        for bin in ["dev", "rel"] {
            let run = Command::new(dir.join(bin)).arg(case).output().unwrap();
            assert_eq!(
                (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
                (panic.is_empty(), want.as_str(), wanterr.as_str()),
                "{} {}",
                bin,
                case
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/with_guards.pat: a field read, a field written
/// and a method called through a guard bound by `with` (a Mutex's, an
/// RwLock's read and write guards, an Arc's lock) and through a guard
/// and an Arc inside `unsafe:` reach the value behind them (fixed bug:
/// the compiled modes read the guard's own box and crashed). The
/// interpreter, the JIT, a dev and a release build print the same lines.
#[test]
fn a_guard_bound_by_with_is_seen_through_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_withguards_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("guards.pat"), std::fs::read_to_string(data.join("with_guards.pat")).unwrap()).unwrap();
    let want = "mutex 1 2\nmutex set 11 22\nmutex again 11\ndrop 11\n\
                read 2 4\nwrite 40 80\nread again 40\ndrop 40\n\
                arc 3 6\ndrop 3\n\
                unsafe 4 8 5 10\ndrop 5\ndrop 4\nend\n";
    let (ok, out, err) = pat(&dir, &["run", "--interp", "guards.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "guards.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["guards.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want, ""),
            "{}",
            bin
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/values/local_types.pat: a local annotated with the value
/// parameters of its function (`var b: simd[T, N]`, `ptr[simd[float,
/// N]]`, `Grid[C, R]`, `ndarray[float, N]`) has the signature's type
/// (fixed bug: "expected N, found N"); the interpreter, the JIT, a dev
/// and a release build print the same lines.
#[test]
fn a_local_typed_by_value_parameters_runs_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_localtypes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/values");
    std::fs::write(dir.join("locals.pat"), std::fs::read_to_string(data.join("local_types.pat")).unwrap()).unwrap();
    let want = "simd[2.0, 4.0, 6.0, 8.0]\nsimd[2.0, 4.0, 6.0, 8.0]\nsimd[2, 4, 6, 8, 10, 12, 14, 16]\n(23, 6)\n2\n";
    let (ok, out, err) = pat(&dir, &["run", "--interp", "locals.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "locals.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["locals.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want, ""),
            "{}",
            bin
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/ptr_aug_assign.pat: every `p[i] op= v` through
/// an immutable `ptr` parameter (ints, floats, a `ptr[simd]`) is a store
/// through the pointer (fixed bug: the checker refused it as a change of
/// the binding); the interpreter, the JIT, a dev and a release build
/// print the same line.
#[test]
fn an_augmented_store_through_a_ptr_parameter_runs_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_ptraug_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("aug.pat"), std::fs::read_to_string(data.join("ptr_aug_assign.pat")).unwrap()).unwrap();
    let want = "6 25 -0.375 simd[5, 11, 17, 23]\n";
    let (ok, out, err) = pat(&dir, &["run", "--interp", "aug.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "aug.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["aug.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want, ""),
            "{}",
            bin
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A single file's build takes its C compiler from `CC`:
/// with a gcc-like `CC` (a `.ll` is a linker input it leaves unused,
/// and anything else fails here, naming itself), a dev build runs it and
/// stops on its failure; a release build, which compiles LLVM IR, takes
/// `clang` from the PATH in its place, and with no clang on the PATH
/// stops on an error saying clang is needed.
// (its compilers are shell scripts)
#[cfg(unix)]
#[test]
fn a_single_file_build_takes_cc_and_a_release_build_needs_clang() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("pat_cli_cc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    std::fs::write(dir.join("hi.pat"), "\"\"\"Say hi.\"\"\"\n\ndef main():\n    \"\"\"Say hi.\"\"\"\n    print(\"hi\")\n").unwrap();
    let gcc = dir.join("gcc");
    std::fs::write(
        &gcc,
        "#!/bin/sh\nfor a in \"$@\"; do\n  case \"$a\" in\n    *.ll) echo \"gcc: warning: $a: linker input file unused because linking not done\" >&2; exit 0;;\n  esac\ndone\necho \"fake gcc: not here\" >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&gcc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let patc = |args: &[&str], path: Option<&Path>| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_patc"));
        c.args(args).current_dir(&dir).env("CC", &gcc);
        if let Some(p) = path {
            c.env("PATH", p);
        }
        let o = c.output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    // a dev build compiles its runtime with `CC`
    let (ok, err) = patc(&["hi.pat", "-o", "dev"], None);
    assert!(!ok && err.contains(&format!("{} failed", gcc.display())) && err.contains("fake gcc: not here"), "{}", err);
    // a release build with no clang on the PATH: clang is needed
    let (ok, err) = patc(&["hi.pat", "--release", "-o", "rel"], Some(&dir.join("empty")));
    assert!(!ok, "{}", err);
    assert!(
        err.contains(&format!("a release build compiles LLVM IR, which `{}` does not read and no `clang` on the PATH does: clang is needed", gcc.display())),
        "{}",
        err
    );
    // a release build with clang on the PATH: built by clang
    if Command::new("clang").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let (ok, err) = patc(&["hi.pat", "--release", "-o", "rel"], None);
        assert!(ok, "{}", err);
        let run = Command::new(dir.join("rel")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), "hi\n");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/panic_boundary.pat: a framework's boundary
/// (`pat_call_closure_catching`) catches a handler's panic; the walk
/// drops the handler's values and stops at the boundary, so the caller
/// goes on with its own (it released them, then crashed). The compiled
/// modes (the interpreter has no such boundary).
#[test]
fn a_caught_panic_leaves_the_callers_values_in_every_compiled_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_panicboundary_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing");
    std::fs::write(dir.join("boundary.pat"), std::fs::read_to_string(data.join("panic_boundary.pat")).unwrap()).unwrap();
    let want = ["drop 2", "caught true", "server still has 1", "drop 1", "end", ""].join("\n");
    let (ok, out, err) = pat(&dir, &["run", "boundary.pat"]);
    assert!(ok, "jit: {}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["boundary.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}: {}", bin, String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/chains/bools.pat: booleans compare for equality; an order
/// between them is a TypeError (fixed bug: the compiled modes said
/// `false < true` was true, the interpreter panicked). Every mode prints
/// the equality, then the same panic, and fails.
#[test]
fn bool_ordering_panics_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_boolchain_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/chains");
    std::fs::write(dir.join("bools.pat"), std::fs::read_to_string(data.join("bools.pat")).unwrap()).unwrap();
    let (ok, want, werr) = pat(&dir, &["run", "--interp", "bools.pat"]);
    assert!(!ok);
    assert_eq!(want, "false true true\n");
    assert_eq!(werr, "panic: TypeError: no operator `<` for bool and bool\n");
    let (ok, out, err) = pat(&dir, &["run", "bools.pat"]);
    assert!(!ok);
    assert_eq!((out.as_str(), err.as_str()), (want.as_str(), werr.as_str()), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["bools.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(!run.status.success(), "{}", bin);
        assert_eq!(
            (String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (want.as_str(), werr.as_str()),
            "{}", bin
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Top-level tables (tests/data/tables): a list literal of scalar
/// constants bound without `var` and only read is constant data in the
/// compiled modes (codegen::global_tables). tables.pat: each element
/// type at its edges, compared with the element a function taking the
/// list reads; a table read by index and used as a value; names that
/// shadow one; a module's table named like the program's; the shapes
/// that stay lists. Every mode prints what the interpreter prints, up to
/// the last read's IndexError; the release build holds the 17 tables
/// as constants. early.pat: a table read before its binding ran (the
/// runtime's NameError); overflow.pat: an index that overflows.
#[test]
fn global_tables_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_tables_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tables");
    for f in ["tables.pat", "tablemod.pat", "early.pat", "overflow.pat"] {
        std::fs::write(dir.join(f), std::fs::read_to_string(data.join(f)).unwrap()).unwrap();
    }
    let (ok, want, werr_run) = pat(&dir, &["run", "--interp", "tables.pat"]);
    assert!(!ok);
    // the names that shadow a table are the lint's warnings (pat run
    // prints them; a compiled program runs without them)
    assert_eq!(werr_run.matches(": warning: ").count(), 3, "{}", werr_run);
    let werr: String = werr_run.lines().filter(|l| !l.contains(": warning: ")).map(|l| format!("{}\n", l)).collect();
    assert_eq!(werr, "panic: IndexError: list index out of bounds\n");
    for line in [
        "9223372036854775807 true true\n-9223372036854775808 true true\n",
        "-0.0 -0.0 -inf -inf\n0.0 0.0 5e-324 5e-324\n",
        "8364 true\n128512 true\n0 true\n",
        "255 true 127 true\n",
        "9223372036854775808 true 9223372036854775807\n18446744073709551615 true 0\n",
        "1.1 1.1 true\n-0.0 -0.0 true\n3.4e+38 3.4e+38 true\n1e-45 1e-45 true\n",
        "3 2 3 6 [3, 1, 2] 6 [1, 2, 3] true\ntrue [1, 2] [3, 1, 2] [3, 1, 2]\n312\n",
        "5 82 6 501 105 100\n32 2 128 4 4\n-9223372036854775807 2\n",
        "4 4 [1, 2, 3, 4] 3 7 3\n1.5 -0.0 -0.0 b 7 2\n3 3\n",
    ] {
        assert!(want.contains(line), "{:?} not in {}", line, want);
    }
    let (ok, out, err) = pat(&dir, &["run", "tables.pat"]);
    assert!(!ok);
    assert_eq!((out.as_str(), err.as_str()), (want.as_str(), werr_run.as_str()), "jit");
    let early = ("", "panic: NameError: undefined global `LATE`\n");
    let (ok, out, err) = pat(&dir, &["run", "--interp", "early.pat"]);
    assert!(!ok && out.is_empty() && err == early.1, "{}", err);
    let (ok, out, err) = pat(&dir, &["run", "early.pat"]);
    assert!(!ok);
    assert_eq!((out.as_str(), err.as_str()), early, "jit");
    let overflow = ("2\n", "panic: RuntimeError: integer overflow\n");
    for args in [&["run", "overflow.pat"][..], &["run", "--interp", "overflow.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok);
        assert_eq!((out.as_str(), err.as_str()), overflow, "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        for (f, want) in [("tables", (want.as_str(), werr.as_str())), ("early", early), ("overflow", overflow)] {
            let exe = format!("{}_{}", f, bin);
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([&format!("{}.pat", f), "-o", &exe]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(&exe)).output().unwrap();
            assert!(!run.status.success());
            assert_eq!((String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()), want, "{}", exe);
        }
    }
    let ll = std::fs::read_to_string(dir.join("tables_rel.ll")).unwrap();
    assert_eq!(ll.lines().filter(|l| l.starts_with("@pat_table_") && l.contains(" = internal constant ")).count(), 17);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A table's elements may be constant expressions (codegen::constants).
/// tests/data/tables/folded.pat: every operator and conversion, on each
/// element type, over constants of the program and of another module; the
/// 13 tables are constant data, and hold the values of the interpreter and
/// of the same operations computed at run time (floats by their bits). An
/// operation that panics is left to the program: the same error, after what
/// ran before it, in every mode. A constant expression read before its
/// statement is the NameError.
#[test]
fn constant_expressions_fold_in_tables() {
    let dir = std::env::temp_dir().join(format!("pat_cli_folded_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tables");
    for f in ["folded.pat", "foldmod.pat"] {
        std::fs::write(dir.join(f), std::fs::read_to_string(data.join(f)).unwrap()).unwrap();
    }
    let every_mode = |file: &str| -> (bool, String, String) {
        let want = pat(&dir, &["run", "--interp", file]);
        assert_eq!(pat(&dir, &["run", file]), want, "{} jit", file);
        for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
            let exe = format!("{}_{}", file.trim_end_matches(".pat"), bin);
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", &exe]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(&exe)).output().unwrap();
            let got = (run.status.success(), String::from_utf8_lossy(&run.stdout).to_string(), String::from_utf8_lossy(&run.stderr).to_string());
            assert_eq!(got, want, "{}", exe);
        }
        want
    };
    let (ok, out, err) = every_mode("folded.pat");
    assert!(ok, "{}", err);
    assert!(out.starts_with("5 4096 11 3 3 3\n100\n200\n7\n401\n401\n99\n-4\n-3\n1\n-1\n4611686018427387904\n"), "{}", out);
    assert!(out.ends_with("; b 5 0 8 [5, 0, 5, 0, 5, 0, 5, 0]\n"), "{}", out);
    // folded and computed: the ints, the floats, the float32s
    assert!(["33\ntrue\n", "5.0\ntrue\n", "16777216.0\ntrue\n"].iter().all(|l| out.contains(l)), "{}", out);
    let tables = |f: &str| {
        let ll = std::fs::read_to_string(dir.join(f)).unwrap();
        ll.lines().filter(|l| l.starts_with("@pat_table_") && l.contains(" = internal constant ")).count()
    };
    assert_eq!(tables("folded_rel.ll"), 13);
    let main = "\ndef main():\n    \"\"\"An element.\"\"\"\n    print(T[0])\n";
    for (i, (table, want)) in [
        ("T = [1, TOP + 1]", "RuntimeError: integer overflow"),
        ("T = [1, -(-TOP - 1)]", "RuntimeError: integer overflow"),
        ("T = [1, 1 // (TOP - TOP)]", "RuntimeError: division by zero"),
        ("T = [1, 1 % (TOP - TOP)]", "RuntimeError: division by zero"),
        ("T = [1, 1 << (N - 236)]", "RuntimeError: shift overflow"),
        ("T = [1, 1 >> -N]", "RuntimeError: shift overflow"),
        ("T = [uint8(1), uint8(N)]", "RuntimeError: integer overflow"),
        ("T = [uint8(1), uint8(200) + uint8(100)]", "RuntimeError: integer overflow"),
        ("T = [uint8(1), uint8(1) << 8]", "RuntimeError: shift overflow"),
        ("T = [int8(1), -int8(-128)]", "RuntimeError: integer overflow"),
        ("X = TOP * 2\nT = [1, X]", "RuntimeError: integer overflow"),
    ]
    .iter()
    .enumerate()
    {
        let file = format!("fail{}.pat", i);
        let src = format!("\"\"\"An element that panics.\"\"\"\n\nTOP = 9223372036854775807\nN = 300\nprint(\"before\")\n{}\nprint(\"after\")\n{}", table, main);
        std::fs::write(dir.join(&file), src).unwrap();
        let (ok, out, err) = every_mode(&file);
        assert!(!ok);
        assert_eq!((out.as_str(), err), ("before\n", format!("panic: {}\n", want)), "{}", table);
        assert_eq!(tables(&format!("fail{}_rel.ll", i)), 0, "{}", table);
    }
    for (file, bind, read) in [("early1.pat", "LATE = 2 + 3", "LATE"), ("early3.pat", "K = 2\nLATE = K", "LATE"), ("early2.pat", "K = 2\nLATE = [K, K + 1]", "LATE[1]")] {
        let src = format!(
            "\"\"\"A constant read too soon.\"\"\"\n\ndef read() -> int:\n    \"\"\"The constant.\n\n    returns: it.\n    \"\"\"\n    return {}\n\nN = read()\n{}\n\ndef main():\n    \"\"\"Print.\"\"\"\n    print(N)\n",
            read, bind
        );
        std::fs::write(dir.join(file), src).unwrap();
        assert_eq!(every_mode(file), (false, String::new(), "panic: NameError: undefined global `LATE`\n".to_string()), "{}", file);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Dict updates that read a pair then write it, which the compiled modes
/// do over one probe (`__dict_pos`, src/mir_lib.rs), print what the
/// interpreter prints (tests/data/dicts/updates.pat: int, float, char,
/// bool, string and tuple keys; growth across index sizes; removals
/// between a read and a write; dicts cloned by the runtime's C code and
/// updated after; iteration order after updates and removals).
#[test]
fn dict_updates_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_dictupdates_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dicts/updates.pat")).unwrap();
    std::fs::write(dir.join("u.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "u.pat"]);
    assert!(ok, "{}", err);
    // what the program prints is checked, not only equal across modes
    for line in [
        "15:318461306 27:760500883 51:481768221 99:809731362 300:414535262 3000:831495589 5003:154872896\n",
        "{-1.0: 95, -0.5: 100, 0.0: 222, 0.5: 110, 1.0: 74, 1.5: 78, 2.0: 82, 2.5: 86, 3.0: 90}\n",
        "{a: 9, b: 2, r: 2, c: 1, d: 1, ,: 1,  : 1, l: 1, k: 1, z: 1, m: 1} {true: 135, false: 300}\n",
        "[(0, 1000), (10, 1), (30, 1003), (70, 1008), (80, 8), (90, 9), (110, 3036), (50, -7)]\n[(5, 5), (6, 6), (7, 7)]\n",
    ] {
        assert!(want.contains(line), "{}", line);
    }
    let (ok, out, err) = pat(&dir, &["run", "u.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["u.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    // the updates are rewritten to one probe
    assert!(std::fs::read_to_string(dir.join("rel.ll")).unwrap().contains("__dict_pos"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Dicts and sets of fixed-width numbers (tests/data/dicts/fixed_width.pat):
/// every key type against int, float, str and five fixed-width value
/// types, the sets of the same element types, dicts that grow, such dicts
/// in other values. A dict with a float16 or bfloat16 on one side and
/// another number on the other was displayed with the other side's slots
/// read as boxes in the compiled modes (the literal built boxes on both
/// sides, the formatter read the other side raw). Every mode prints what
/// the interpreter prints.
#[test]
fn dict_fixed_width_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_dictfixed_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dicts/fixed_width.pat")).unwrap();
    std::fs::write(dir.join("w.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "w.pat"]);
    assert!(ok, "{}", err);
    // what the program prints is checked, not only equal across modes
    for line in [
        "float16 int {0.5: 7, 1.5: 17, 2.5: 27}\n3 true true false\ntrue true\n{1.5: 37, 2.5: 27}\n",
        "int8 float16 {1: 0.5, 2: 1.5, 3: 2.5}\n",
        "float32 bfloat16 {0.5: 0.5, 1.5: 1.5, 2.5: 2.5}\n",
        "uint64 float16 {1: 0.5, 2: 1.5, 3: 2.5}\n",
        "200 150 100 120\n",
        "{0.0: 1}\n[{0.0: 1}, {0.0: 1, 1.5: 2}] false\n{x: {1: 0.5}, y: {2: 1.5, 3: 2.5}}\n({0.0: 1}, 5)\n",
    ] {
        assert!(want.contains(line), "{:?} not in {}", line, want);
    }
    let (ok, out, err) = pat(&dir, &["run", "w.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Comparison chains (tests/data/chains): `0 < x < 10` on
/// an int32 stopped every compiled mode at "chained comparisons not
/// supported". fixed.pat: the ten fixed-width types at the ends of their
/// ranges; types.pat: int, float with a NaN, float16 and float32 NaNs,
/// char, str, bool, a class with printing comparison operators, Option,
/// list, tuple, dict and `in`; positions.pat: a chain in a loop test, a
/// comprehension, a lambda, a generic function, a class held by value,
/// strings made at each step, under `and`, `or` and a condition;
/// order.pat: calls that print, showing when each operand is evaluated:
/// left to right, each once, none to the right of the first false
/// comparison (Python's chain), in chains of three to five operands
/// stopping at each comparison, with `==`, `!=`, `in` and `not in`
/// mixed, on int, int32, uint8 against int literals, float with a NaN in
/// the middle, str, bool and a class, under `and`, `or`, `not`, in a
/// conditional expression, a `while` condition, a comprehension's filter,
/// an f-string and an argument, and a comprehension and a try-expression
/// to the right of a false comparison; owned.pat: operands that own a
/// value (a class with a `drop`, strings and lists made at each step, a
/// held name, a `move` reached and not reached), each released once at
/// the comparison that uses it last or where the chain stops; stops.pat:
/// a raise or a panic in an operand to the right of a false comparison
/// does not happen, one reached does (the values held then are dropped),
/// and the program ends at a panic in an operand reached. Every mode
/// prints what the interpreter prints.
#[test]
fn comparison_chains_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_chainsmodes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/chains");
    for (file, lines) in [
        (
            "fixed",
            &[
                "int8 true true true true true true\nint8 false false false true true\nint8 false true false false true\nint8 in -128 false true false\n",
                "uint64 in 18446744073709551615 false true false\nuint64 in 1 true true false\nuint64 in 9223372036854775808 true true false\n",
                "float16 out 65504.0\n",
                "float32 true true true true true true\nfloat32 false false false true true\n",
            ][..],
        ),
        (
            "types",
            &[
                "true true false true true false\nfalse false false false true true\n",
                "true true false true\nfalse false true false\n",
                "  lt 1 2\n  lt 2 3\ntrue\n  lt 1 3\n  lt 3 2\nfalse\n",
                "  le 1 1\n  eq 1 1\n  lt 1 3\ntrue\n",
            ][..],
        ),
        ("positions", &["22\n5\n[3, 7, -1]\ntrue true\ntrue true false\n", "true false true false true\ntrue false true true\n"][..]),
        (
            "order",
            &[
                "five operands, false at each comparison, then true\n  a\n  b\nfalse\n  a\n  b\n  c\nfalse\n  a\n  b\n  c\n  d\nfalse\n  a\n  b\n  c\n  d\n  e\nfalse\n  a\n  b\n  c\n  d\n  e\ntrue\n",
                "uint8 against int literals\n  m\n  m\ntrue false\n",
                "  a\n  b\nfalse\n  a\n  b\nfalse\n  a\n  b\n  c\ntrue\n  a\n  b\nfalse\n  a\n  b\n  c\n  d\ntrue\n  a\n  b\n  c\nfalse\n",
                "a NaN in the middle\n  m\n  l\n  m\n  r\nfalse true\n",
                "W, false at the second\n  a\n  b\n  le 1 2\n  c\n  gt 2 5\nfalse\n",
                "  a\n  b\nfalse\nin a loop\n",
                "a while condition\n  lo\n  k\n  hi\n  lo\n  k\n  hi\n  lo\n  k\n  hi\n2\n",
                "an f-string and an argument\n  a\n  b\n  d\n  e\n  f\nfalse true\n  a\n  b\n  c\n  e\n1\n",
                "comparison\n  a\n  b\nfalse\n  a\n  b\n  c\n  c\ntrue\n  a\n  b\nfalse\n",
            ][..],
        ),
        (
            "owned",
            &[
                "whole\n  make 1\n  make 2\n  drop 1\n  make 3\n  drop 2\n  drop 3\ntrue\n",
                "stops at the second\n  make 1\n  make 3\n  drop 1\n  make 2\n  drop 3\n  drop 2\nfalse\n",
                "a held value in the middle\n  make 1\n  drop 1\n  make 3\n  drop 3\n  make 1\n  drop 1\n  make 8\n  drop 8\nfalse true\n",
                "a moved value not reached\n  make 2\n  make 1\n  drop 2\n  drop 1\nfalse\n",
                "a moved value reached\n  make 2\n  make 3\n  drop 2\n  drop 3\n  drop 11\ntrue\n",
                "strings\n30296\nlists\n1425\nend\n  drop 10\n  drop 7\n",
            ][..],
        ),
        (
            "stops",
            &[
                "0 false\n  boom 5\n1 false\n  boom -1\n2 raised negative\n  boom -1\n3 raised negative\n",
                "  drop 2\n  drop 1\n4 false\n  drop 1\n  dboom -1\n  drop 2\n5 raised negative\n  dboom 3\n  drop 1\n  dboom -1\n  drop 3\n6 raised negative\n",
                "false false\na division by zero to the right of a false comparison\nfalse\nan index out of range reached\n",
            ][..],
        ),
    ] {
        let name = format!("{}.pat", file);
        std::fs::copy(data.join(&name), dir.join(&name)).unwrap();
        // stops.pat ends at a panic: its message is compared too
        let panics = file == "stops";
        let (ok, want, werr) = pat(&dir, &["run", "--interp", &name]);
        assert_eq!(ok, !panics, "{}: {}", file, werr);
        let werr = if panics { werr } else { String::new() };
        if panics {
            assert_eq!(werr, "panic: IndexError: list index out of bounds\n");
        }
        // what the program prints is checked, not only equal across modes
        for line in lines {
            assert!(want.contains(line), "{}: {:?} not in {}", file, line, want);
        }
        let (ok, out, err) = pat(&dir, &["run", &name]);
        assert_eq!(ok, !panics, "{}: {}", file, err);
        assert_eq!((out.as_str(), if panics { err.as_str() } else { "" }), (want.as_str(), werr.as_str()), "{}: jit", file);
        for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([name.as_str(), "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(bin)).output().unwrap();
            assert_eq!(run.status.success(), !panics, "{}: {}", file, bin);
            let err = if panics { String::from_utf8_lossy(&run.stderr).to_string() } else { String::new() };
            assert_eq!((String::from_utf8_lossy(&run.stdout).as_ref(), err.as_str()), (want.as_str(), werr.as_str()), "{}: {}", file, bin);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Values let go by whichever task holds them last, in every mode, on one
/// thread and on eight, the compiled programs four times on each: tests/data/pool/last_holder.pat
/// (class values in tasks that return, raise or panic, in channels let go
/// with items queued, behind locks, some poisoned), generators.pat
/// (generators let go at a yield, a lock's guard inside them, one whose
/// close raises, futures of event loops in tasks) and mapped.pat (views
/// and clones of mapped .npy files). Each prints what it computed, then
/// the count of values left, zero, and its reports, once each.
#[test]
fn the_last_holder_lets_go_once_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_last_holder_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let failed = "detached task failed: panic: IndexError: list index out of bounds\n";
    let closed = "generator closed with an error: ValueError: sour close\n";
    for (name, out, err) in [
        ("last_holder", "70844 400 882\n70844 400 882\n70844 400 882\nlive 0\n", failed.repeat(18)),
        ("generators", "4896\n4896\n4896\n4896\nlive 0\n", failed.repeat(4) + &closed.repeat(4)),
        ("mapped", "4999014600.0 100\n", failed.repeat(4)),
    ] {
        let file = format!("{}.pat", name);
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pool").join(&file), dir.join(&file)).unwrap();
        for (mode, mut c) in every_mode_commands(&dir, &file) {
            // `pat run` compiles at every run: once on each thread count
            let runs = if mode.starts_with("run") { 1 } else { 4 };
            for threads in ["1", "8"] {
                for _ in 0..runs {
                    let run = c.env("PAT_THREADS", threads).output().unwrap();
                    let stderr = String::from_utf8_lossy(&run.stderr);
                    let mut lines: Vec<&str> = stderr.split_inclusive('\n').collect();
                    lines.sort();
                    assert!(run.status.success(), "{} {} {}: {}", name, mode, threads, stderr);
                    assert_eq!(String::from_utf8_lossy(&run.stdout), out, "{} {} {}: {}", name, mode, threads, stderr);
                    assert_eq!(lines.concat(), err, "{} {} {}", name, mode, threads);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sixteen tasks meet twenty classes and forty enum variants
/// for the first time together, each from another one on: a class or a
/// variant one task adds to the runtime's tables is read by the others
/// while they add theirs.
#[test]
fn tasks_meet_classes_and_variants_together_in_every_mode() {
    let n = 20;
    let mut src = String::from("\"\"\"Classes and variants new to many tasks at once.\"\"\"\n");
    for i in 0..n {
        src += &format!(
            r#"
class C{i}:
    """A class.

    a{i}: a number.
    s: a string.
    """
    a{i}: int
    s: str

enum E{i}:
    """An enum.

    A{i}: a number.
    B{i}: nothing.
    """
    A{i}(int)
    B{i}

def f{i}(k: int) -> int:
    """Make each.

    k: a number.
    returns: a sum.
    """
    var c = C{i}(k, "x")
    var l: list[E{i}] = [A{i}(k), B{i}]
    return c.a{i} + len(str(c)) + len(str(l))
"#
        );
    }
    src += "\ndef any_of(i: int, k: int) -> int:\n    \"\"\"The i-th.\n\n    i: which.\n    k: a number.\n    returns: its sum.\n    \"\"\"\n";
    for i in 0..n {
        src += &format!("    if i == {i}:\n        return f{i}(k)\n");
    }
    src += &format!(
        r#"    return 0

def work(first: int) -> int:
    """All of them, three times.

    first: where to start.
    returns: the sum.
    """
    var t = 0
    for i in range({}):
        t += any_of((first * 7 + i) % {n}, 5)
    return t

def main():
    """Sixteen tasks."""
    var ts: list[Task[int]] = []
    for i in range(16):
        ts.append(spawn work(i))
    for t in move ts:
        print(t.join())
"#,
        3 * n
    );
    runs_in_every_mode("task_tables", &src, &"2100\n".repeat(16));
}

/// Parallel and serial phases in turn (tests/data/pool/phases.pat): the
/// counts go back to plain whenever the pool is idle and to atomic at
/// each submission; par_map over strings and objects, spawn and join, a
/// failing task, nested joins, a channel's producer running while the
/// main thread reads what it shares, detached tasks ending meanwhile.
/// Every mode prints the interpreter's results, several runs each.
#[test]
fn pool_phases_switch_counts() {
    let dir = std::env::temp_dir().join(format!("pat_cli_poolphases_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pool/phases.pat")).unwrap();
    std::fs::write(dir.join("p.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "p.pat", "8"]);
    assert!(ok, "{}", err);
    assert!(want.contains("round 0 74304\n") && want.contains("total 720501\n"), "{}", want);
    for _ in 0..3 {
        let (ok, out, err) = pat(&dir, &["run", "p.pat", "8"]);
        assert!(ok, "{}", err);
        assert_eq!(out, want, "jit");
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["p.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        for _ in 0..10 {
            let run = Command::new(dir.join(bin)).arg("8").output().unwrap();
            assert!(run.status.success(), "{}: {}", bin, String::from_utf8_lossy(&run.stderr));
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `DataFrame.transform` ("clr", "closure", "hellinger") on a table with
/// zeros, a negative value, NaN, an infinity, an int column, a repeated
/// column, a view, an empty frame and the error cases: the values print
/// at full precision, so the exact bits are pinned (they are those of
/// the row-by-row code that went before: each row's sum adds in column
/// order), and every mode prints what the interpreter prints.
#[test]
fn dataframe_transform_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_transform_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/transform/cases.pat")).unwrap();
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "t.pat"]);
    assert!(ok, "{}", err);
    for line in [
        "0.748933068388498 -2.2467992051654933 1.6652238002626527 -0.16735766348565728 1.5\n",
        "nan nan nan nan 7.5\n",
        "-inf nan -inf -inf 8.5\n",
        "0.36407766990291257 0.0048543689320388345 0.5825242718446602 0.04854368932038835\n",
        "-0.5 1.0 0.0 0.5\n",
        "0.0 nan 0.0 0.0\n",
        "id:str a:float b:float c:float n:float k:float 0\n",
        "ValueError transform: unknown transform alr\n",
        "ValueError no column nope\n",
        "clr 1.4725998198628076e-12 18816.00692219835 -3.637059309566858 6.846854172714445\n",
        "closure 257.0000000000001 252.77818871718753 2.7838323553884928e-05 0.996762188494944\n",
    ] {
        assert!(want.contains(line), "{}", line);
    }
    let (ok, out, err) = pat(&dir, &["run", "t.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `DataFrame.column` on wide frames (64 columns and more have a lookup
/// table a verb or a reader fills): frames a program builds field by field
/// and frames each verb and the readers build, duplicate names (the first
/// column wins), a missing name, names edited in place, a frame of 2,000
/// columns read by name. Every mode prints what the interpreter prints,
/// and the lines below are what it printed before the table.
#[test]
fn dataframe_column_by_name_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_frameindex_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/frame_index/cases.pat")).unwrap();
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "t.pat"]);
    assert!(ok, "{}", err);
    for line in [
        "duplicates 102 3 true\n  c0=0,0,0\n  c5=5,5,5\n  c99=99,99,99\n  c100=none\n",
        "big 2000 3 true\n  c0=0,1,2\n  c1000=100000,100001,100002\n  c1999=199900,199901,199902\n  c2000=none\n  =none\n",
        "total 199900000 199900000 199900000\n",
        "select 68 3 true\n  c3=300,301,302\n  c4=400,401,402\n  c9=900,901,902\n  c69=6900,6901,6902\n  c70=none\n  c0=none\n",
        "with_column replace 100 3 true\n  c7=1600,1602,1604\n",
        "drop_columns 98 3 true\n  c2=none\n  c3=300,301,302\n  c50=none\n",
        "drop_columns many 80 3 true\n  c10=none\n  c11=1100,1101,1102\n  c48=none\n  c49=4900,4901,4902\n  c99=9900,9901,9902\n  nope=none\n",
        "join 101 1 true\n  c0=0\n  c1=100\n  z=6\n  c99=9900\n",
        "read_df 200 3 true\n  c0=0,1,2\n  c1=100,101,102\n  c199=19900,19901,19902\n  c200=none\n",
        "renamed 100 3 true\n  renamed=300,301,302\n  c3=none\n  c4=400,401,402\n  c99=9900,9901,9902\n",
        "appended 101 3 true\n  late=42,43,44\n  renamed=300,301,302\n  c99=9900,9901,9902\n  c100=none\n",
    ] {
        assert!(want.contains(line), "{}", line);
    }
    let (ok, out, err) = pat(&dir, &["run", "t.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `sorted(xs, reverse = true)` and `sorted(xs, key = f)` with and
/// without `reverse`: lists of the scalar types and keys of every kind
/// (the compiled modes sort the values, or the keys with their positions,
/// themselves), string, tuple and class keys (through `<`), lengths around
/// the runs of 16, ties (stability in both directions), floats with NaNs
/// and zeros of both signs (the order of each shows), a key function with
/// a side effect (called once per element, in order, before any
/// comparison) and results that are copies. Every mode prints what the
/// interpreter prints, and the lines below are what it printed before the
/// compiled modes sorted values.
#[test]
fn sorted_reversed_and_keyed_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_sortedkeys_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sorting/sorted.pat")).unwrap();
    std::fs::write(dir.join("s.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "s.pat"]);
    assert!(ok, "{}", err);
    for line in [
        "rev4097 4097 49 0 -50 214603082\n",
        "lowr4097 4097 48 45 -7 909631213\n",
        "fkr4097 4097 1836 2002 4056 34592185\n",
        // NaN has no place of its own among the keys of a merge: the
        // order descending (and by NaN keys) is the bottom-up merge's
        "[3.0, 0.0, -0.0, -0.0, 0.0, -0.0, nan, 0.0, -0.0, -3.0, nan, 0.0]\n",
        "[-3.0, 0.0, -0.0, -0.0, 0.0, -0.0, 0.0, -0.0, 0.0, 3.0, nan, nan]\n",
        "[-3.0, 0.0, -0.0, -0.0, 0.0, -0.0, -0.0, 3.0, nan, 0.0, nan, 0.0]\n",
        "[nan, 2.0, 1.0, nan, -1.0, nan] [-1.0, 1.0, 2.0, nan, nan, nan] [nan, 1.0, nan, -1.0, 2.0, nan]\n",
        // no NaN: zeros of both signs keep their order, descending too
        "[inf, inf, 1.5, 0.0, -0.0, -inf, -inf] [inf, inf, 1.5, 0.0, -0.0, -inf, -inf]\n",
        "[2.5, 1.0, 0.0, -0.0, -0.0, 0.0, -1.0] [0.0, -0.0, -0.0, 0.0, -1.0, 1.0, 2.5]\n",
        "recs true\n",
        "0 1 2 100 200 300 0 0 0\n",
        "[5, 3, 8, 1, 9, 2, 7, 4, 6, 0, 11, 13, 12, 10, 15, 14, 18, 17, 16, 19, 22, 21, 20] [5, 0, 10, 15, 20, 1, 6, 11, 16, 21, 2, 7, 12, 17, 22, 3, 8, 13, 18, 9, 4, 14, 19]\n",
        "[5, 3, 8, 1, 9, 2, 7, 4, 6, 0, 11, 13, 12, 10, 15, 14, 18, 17, 16, 19, 22, 21, 20] [9, 4, 14, 19, 3, 8, 13, 18, 2, 7, 12, 17, 22, 1, 6, 11, 16, 21, 5, 0, 10, 15, 20]\n",
    ] {
        assert!(want.contains(line), "{}", line);
    }
    let (ok, out, err) = pat(&dir, &["run", "s.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["s.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}", bin);
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let ll = std::fs::read_to_string(dir.join("rel.ll")).unwrap();
    assert!(ll.contains("__sortp_runs_slow") && ll.contains("__sort_values"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `pat test` compiles a file's tests on one thread: it runs each test
/// in a child it forks, and a child of a process that has had a second
/// thread dies at its first use of an Objective-C class on macOS (Metal
/// behind std.gpu, Accelerate). A file of 48 functions, which `pat run`
/// compiles on several threads where there are several cores: under
/// `pat test`, PAT_TIME names the serial compile and no thread count.
// (it forks after the compile; on Windows each test is a process of its own)
#[cfg(unix)]
#[test]
fn pat_test_compiles_on_one_thread() {
    let dir = std::env::temp_dir().join(format!("pat_cli_testthreads_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut src = String::from("\"\"\"Many functions.\"\"\"\n\n");
    for i in 0..48 {
        src.push_str(&format!("def f{i}(x: int) -> int:\n    \"\"\"Add {i}.\n\n    x: the number.\n    returns: the sum.\n    \"\"\"\n    return x + {i}\n\n"));
    }
    src.push_str("def test_sum():\n    \"\"\"The functions add up.\"\"\"\n    var s = 0\n");
    for i in 0..48 {
        src.push_str(&format!("    s += f{i}(1)\n"));
    }
    src.push_str("    assert s == 1176\n");
    std::fs::write(dir.join("test_many.pat"), src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(["test", "--file", "test_many.pat"]).env("PAT_TIME", "1").current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}", err);
    assert!(err.contains("clif: inline") && !err.contains("threads)"), "{}", err);
    let (ok, out, err) = pat(&dir, &["test", "test_many.pat"]);
    assert!(ok && out.contains("1 passed, 0 failed"), "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program with a foreign library loaded has its tests run each in a
/// fresh process, not forked from the compiling one: a forked child keeps
/// the library's memory but not what it set up outside it (Metal's ports
/// and threads, a driver's state). The library's constructor records the
/// pid of the process that loads it; each test checks that this is its
/// own pid, for a `[build] link` library and for a package's `[native]`
/// C files that do not say `fork_safe = "true"` (no key, `"false"`), with
/// the report of a passing test, a failed `assert` and a crash as for a
/// file without a library. Native C files that say `fork_safe = "true"`
/// are forked from one compile (the library was loaded by the compiling
/// process, whose pid is not the test's), whether they name a system
/// library or not.
#[test]
fn pat_test_runs_each_test_where_the_library_was_loaded() {
    let tests = r#""""Tests that run in the process that loaded the library."""

extern "C":
    fn pidlib_here() -> int
    fn pidlib_loaded_by() -> int
    fn abort()


def test_loaded_here():
    """The library was loaded by this very process."""
    unsafe:
        assert pidlib_loaded_by() == pidlib_here(), "loaded by another process"


def test_loaded_here_too():
    """So it was for the next test."""
    unsafe:
        assert pidlib_loaded_by() == pidlib_here(), "loaded by another process"


def test_b():
    """A failed assert."""
    print("out b")
    assert 1 == 2, "b broke"


def test_c():
    """Killed by a signal."""
    unsafe:
        abort()
"#;
    let c = "#include <unistd.h>\nstatic long long loaded_by;\n__attribute__((constructor)) static void pidlib_init(void) { loaded_by = getpid(); }\nlong long pidlib_loaded_by(void) { return loaded_by; }\nlong long pidlib_here(void) { return getpid(); }\n";
    let base = std::env::temp_dir().join(format!("pat_cli_testlib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for how in ["link", "native", "native_false", "forked", "forked_libs"] {
        // (Windows has no fork: each test loads the library)
        if cfg!(windows) && how.starts_with("forked") {
            continue;
        }
        let dir = base.join(how);
        std::fs::create_dir_all(&dir).unwrap();
        // a native library that says `fork_safe = "true"` is forked
        // from: its tests are forked, the library loaded by the
        // compiling process; one with no key, or another value, is not
        let forked = how.starts_with("forked");
        let wrong = if forked { "loaded by the test's own process" } else { "loaded by another process" };
        let tests = if forked { tests.replace("== pidlib_here(), \"loaded by another process\"", "!= pidlib_here(), \"loaded by the test's own process\"") } else { tests.to_string() };
        std::fs::write(dir.join("lib_test.pat"), tests).unwrap();
        std::fs::write(dir.join("pidlib.c"), c).unwrap();
        if how == "link" {
            let lib = &shared_library("pidlib");
            let cc = Command::new(patc::codegen::host_cc()).args(["-shared", "-fPIC", "-o", lib, "pidlib.c"]).current_dir(&dir).status();
            if !cc.map(|s| s.success()).unwrap_or(false) {
                eprintln!("no C compiler: skipped");
                let _ = std::fs::remove_dir_all(&base);
                return;
            }
            std::fs::write(dir.join("pat.toml"), "[package]\nname = \"lib\"\n\n[build]\nlink = [\"pidlib\"]\n").unwrap();
        } else {
            let fork = match how {
                "native_false" => "fork_safe = \"false\"\n",
                "forked" => "fork_safe = \"true\"\n",
                // a native that names a system library and says it is fork-safe
                "forked_libs" => "libs = [\"m\"]\nfork_safe = \"true\"\n",
                _ => "",
            };
            std::fs::write(dir.join("pat.toml"), format!("[package]\nname = \"lib\"\n\n[native]\nlib = \"pidlib\"\nc = [\"pidlib.c\"]\n{}", fork)).unwrap();
        }
        // (a bare file name does not find a manifest's [native] section:
        // the project's root is the empty path, which cannot be resolved)
        let f = if how == "link" { "lib_test.pat" } else { "./lib_test.pat" };
        let (ok, out, err) = pat(&dir, &["test", f]);
        assert!(!ok, "{}: {}{}", how, out, err);
        for line in [
            format!("{}::test_loaded_here ... ok", f),
            format!("{}::test_loaded_here_too ... ok", f),
            format!("{}::test_b ... FAILED", f),
            format!("{}::test_c ... FAILED", f),
            format!("---- {}::test_b ----\nout b\npanic: b broke", f),
            KILLED.to_string(),
            "2 passed, 2 failed".to_string(),
        ] {
            assert!(out.contains(&line), "{}: missing {:?} in\n{}{}", how, line, out, err);
        }
        assert!(!out.contains(wrong), "{}: {}", how, out);
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A release executable of many functions and a generator, built as one
/// module and as modules compiled apart (PAT_RELEASE_PARTS, each cached by
/// its text; ThinLTO then links the runtime's files as modules too):
/// it prints what the interpreter prints, and after one function changes
/// the rebuild prints the change (no module's stale object is reused).
#[test]
fn split_release_builds_rebuild_what_changed() {
    let dir = std::env::temp_dir().join(format!("pat_cli_split_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = |k: i64| {
        let mut src = String::from("\"\"\"Many functions.\"\"\"\n");
        for i in 0..120 {
            let body = if i == 77 { format!("x * {}", k) } else { format!("x + {}", i) };
            src.push_str(&format!("\ndef f{}(x: int) -> int:\n    \"\"\"A step.\n\n    x: the value.\n    returns: the next.\n    \"\"\"\n    return {}\n", i, body));
        }
        src.push_str("\ndef numbers(n: int) -> Iterator[int]:\n    \"\"\"Numbers.\n\n    n: how many.\n    returns: them.\n    \"\"\"\n    for i in range(n):\n        yield i\n");
        src.push_str("\ndef main():\n    \"\"\"Chain the steps.\"\"\"\n    var g = numbers(3)\n    print(g.next(), list(g))\n    var x = 1\n");
        for i in 0..120 {
            src.push_str(&format!("    x = f{}(x) % 1000003\n", i));
        }
        src.push_str("    print(x)\n");
        src
    };
    for k in [3, 5] {
        std::fs::write(dir.join("m.pat"), program(k)).unwrap();
        let (ok, want, err) = pat(&dir, &["run", "--interp", "m.pat"]);
        assert!(ok, "{}", err);
        for parts in ["1", "5"] {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", "m", "--release"]).env("PAT_RELEASE_PARTS", parts).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join("m")).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "k = {}, {} modules", k, parts);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A release build's functions carry the target attributes clang gives
/// the C runtime's (`"target-cpu"`, `"target-features"`): every
/// `define` of the LLVM IR refers to the module's attribute group, so
/// the runtime's helpers inline into the program (LLVM inlines only
/// into a caller with the callee's features). A release build compiles
/// with a clang (`ir_cc`: `cc` when it reads LLVM IR, else `clang` on
/// the PATH), so the group is there whatever `cc` is.
#[test]
fn release_ir_carries_the_runtime_target_attributes() {
    let dir = std::env::temp_dir().join(format!("pat_cli_attrs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "\"\"\"Boxes.\"\"\"\n\ndef main():\n    \"\"\"Sum some boxed ints.\"\"\"\n    var xs: list[int] = []\n    for i in range(2000):\n        xs.append(i * 3)\n    var t = 0\n    for x in xs:\n        t += x\n    print(t)\n";
    std::fs::write(dir.join("m.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", "m", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("m")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "5997000\n");
    let ir = std::fs::read_to_string(dir.join("m.ll")).unwrap();
    let defines: Vec<&str> = ir.lines().filter(|l| l.starts_with("define ")).collect();
    assert!(!defines.is_empty());
    let group = ir.lines().find(|l| l.starts_with("attributes #0 = {")).expect("no attribute group");
    assert!(group.contains("\"target-cpu\"="), "{}", group);
    for d in &defines {
        assert!(d.ends_with(" #0 {"), "{}", d);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.plot with French text (tests/data/plot/french.pat), in every
/// mode: the PNG draws é, Œ, « », ß, ¿, … and € (the font holds Latin-1
/// and French punctuation: each title's image differs from the one of
/// its letters beyond ASCII as `?`); km's risk table and p-value take
/// their labels (`risk_label`, `pval_label`), and a group's name in the
/// risk table ends clear of the first count, which is centred on its
/// tick.
#[test]
fn plot_draws_french_text_and_km_labels() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/plot/french.pat")).unwrap();
    let dir = std::env::temp_dir().join(format!("pat_cli_plotfr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), src).unwrap();
    let want = "négatif true\nprobabilité true\nŒuvre true\n«» true\nß¿ true\n…€ true\n";
    let check_svg = |what: &str| {
        let svg = std::fs::read_to_string(dir.join("km.svg")).unwrap();
        assert!(svg.contains(">Effectifs à risque<") && svg.contains(">Test du log-rank : p = "), "{}: {}", what, svg);
        assert!(!svg.contains("Number at risk") && !svg.contains("Log-rank"), "{}", what);
        // the x of the first <text> holding `body` and carrying `attr`
        let x_of = |body: &str, attr: &str| -> f64 {
            let at = svg.match_indices(body).map(|(i, _)| i).find(|&i| svg[..i].rfind("<text").map(|t| svg[t..i].contains(attr)).unwrap_or(false)).unwrap();
            let t = svg[..at].rfind("<text x=\"").unwrap() + 9;
            svg[t..].split('"').next().unwrap().parse().unwrap()
        };
        let name = x_of(">IOScope 4 négatif<", "text-anchor=\"end\"");
        let count = x_of(">93<", "text-anchor=\"middle\"");
        // "93" at 11.2 px is 12.5 px wide: its left half, then a gap
        assert!(count - name >= 6.2 + 2.0, "{}: the name ends at {}, the count is centred at {}", what, name, count);
    };
    for args in [vec!["run", "--interp", "f.pat"], vec!["run", "f.pat"]] {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(&args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&o.stderr));
        check_svg(&format!("{:?}", args));
    }
    for release in [false, true] {
        let mut a = vec!["f.pat", "-o", "f"];
        if release {
            a.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(dir.join("f")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
        check_svg(&format!("release={}", release));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.plot's facets, annotations, set ticks and PDF
/// (tests/data/plot/features.pat): every mode, wasm included, writes the
/// same SVG, PNG and PDF bytes; the SVGs hold what the settings say (the
/// marks outside the limits left out, the ticks on a facet grid's outer
/// panels, no control character); each PDF's cross-reference table points
/// at its objects, and its text reads back as written (with pdftotext,
/// when installed); a wrong setting is a ValueError.
#[test]
fn plot_facets_annotations_ticks_and_pdf() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/plot/features.pat")).unwrap();
    let dir = std::env::temp_dir().join(format!("pat_cli_plotnew_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), src).unwrap();
    let panels = "Lyon [0, 1]\nParis [2, 3]\nNice [4]\ntrue true count\n";
    let want = format!(
        "{panels}{panels}ValueError(\"std.plot: set_xticks has 2 positions and 1 labels\")\nValueError(\"std.plot: set_yticks has 0 positions and 1 labels\")\nValueError(\"std.plot: set_xtick_angle wants -90 to 90 degrees, got 120.0\")\nValueError(\"std.plot: unknown ha middle (left, center or right)\")\nValueError(\"std.plot: unknown va center (bottom, middle or top)\")\nValueError(\"std.plot: unknown marker o (circle, triangle, square, diamond, triangle_down, plus, cross, open_circle, open_triangle, open_square, open_diamond, open_triangle_down)\")\nValueError(\"std.plot: shape_by has 1 labels for 2 points\")\nValueError(\"std.plot: unknown facet scales loose (fixed, free, free_x or free_y)\")\n"
    );
    let names: Vec<String> = ["annotated", "facet_fixed", "facet_free", "markers", "markers_facet", "hostile"]
        .iter()
        .flat_map(|n| ["svg", "png", "pdf"].iter().map(move |e| format!("{}.{}", n, e)))
        .collect();
    // the files of a run, removed so that the next mode writes its own
    let take = || -> Vec<Vec<u8>> {
        names
            .iter()
            .map(|n| {
                let b = std::fs::read(dir.join(n)).unwrap();
                std::fs::remove_file(dir.join(n)).unwrap();
                b
            })
            .collect()
    };
    let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "f.pat"]).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}", String::from_utf8_lossy(&o.stderr));
    let text = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
    let svg = text("annotated.svg");
    for t in ["inside", "the target", "0.1", "0.25", "1", "low", "high"] {
        assert!(svg.contains(&format!(">{}<", t)), "{}: {}", t, svg);
    }
    for t in ["outside", "negative", "lost target", "100"] {
        assert!(!svg.contains(&format!(">{}<", t)), "{}: {}", t, svg);
    }
    // Lyon's, Paris' and Nice's strips; the count's ticks once; every
    // category under every panel of the shared x, one legend
    let svg = text("facet_fixed.svg");
    for (t, n) in [("Lyon", 1), ("Paris", 1), ("Nice", 1), ("40", 1), ("x", 3), ("y", 3), ("z", 3), ("arm", 1), ("a", 1), ("c", 1), ("count", 1), ("By site", 1)] {
        assert_eq!(svg.matches(&format!(">{}<", t)).count(), n, "{}: {}", t, svg);
    }
    assert!(svg.contains("rotate(-60.0 "), "{}", svg);
    // each panel its own range and categories
    let svg = text("facet_free.svg");
    for (t, n) in [("0", 3), ("40", 1), ("x", 2), ("y", 2), ("z", 1)] {
        assert_eq!(svg.matches(&format!(">{}<", t)).count(), n, "{}: {}", t, svg);
    }
    // the open circle is a ring: the point and its key; one legend entry
    // per group and per shape over the panels, the shapes titled
    let svg = text("markers.svg");
    let circles: Vec<&str> = svg.lines().filter(|l| l.starts_with("<circle")).collect();
    assert_eq!(circles.len(), 4, "{}", svg);
    assert_eq!(circles.iter().filter(|l| l.contains("fill=\"none\" stroke=\"#") && l.contains("stroke-opacity=")).count(), 2, "{}", svg);
    let svg = text("markers_facet.svg");
    for t in ["group", "other", "u", "v", "w", "p", "q"] {
        assert_eq!(svg.matches(&format!(">{}<", t)).count(), 1, "{}: {}", t, svg);
    }
    let svg = text("hostile.svg");
    assert!(!svg.contains('\u{1}') && svg.contains("日本 😀 \u{fffd} end") && !svg.contains("nan") && !svg.contains("inf"), "{}", svg);
    for n in names.iter().filter(|n| n.ends_with(".pdf")) {
        let b = std::fs::read(dir.join(n)).unwrap();
        assert!(b.starts_with(b"%PDF-1.4\n") && b.ends_with(b"%%EOF\n"), "{}", n);
        let s = String::from_utf8_lossy(&b[b.len() - 60..]).to_string();
        let at: usize = s.split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let table = String::from_utf8(b[at..].to_vec()).unwrap();
        let mut lines = table.lines();
        assert_eq!(lines.next(), Some("xref"), "{}", n);
        let count: usize = lines.next().unwrap().strip_prefix("0 ").unwrap().parse().unwrap();
        assert_eq!(lines.next(), Some("0000000000 65535 f "), "{}", n);
        for k in 1..count {
            let off: usize = lines.next().unwrap().split(' ').next().unwrap().parse().unwrap();
            assert!(b[off..].starts_with(format!("{} 0 obj\n", k).as_bytes()), "{}: object {}", n, k);
        }
    }
    if let Ok(o) = Command::new("pdftotext").args(["-enc", "UTF-8", "hostile.pdf", "-"]).current_dir(&dir).output() {
        let t = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(t.contains("(a) \\ \\( ) <&> 日本 😀 \u{fffd} end"), "{}", t);
    }
    let first = take();
    let same = |what: &str, out: &std::process::Output| {
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", what, String::from_utf8_lossy(&out.stderr));
        for (i, b) in take().iter().enumerate() {
            assert!(*b == first[i], "{}: {} differs", what, names[i]);
        }
    };
    let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "--interp", "f.pat"]).current_dir(&dir).output().unwrap();
    same("interpreter", &o);
    for release in [false, true] {
        let mut a = vec!["f.pat", "-o", "f"];
        if release {
            a.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(dir.join("f")).current_dir(&dir).output().unwrap();
        same(if release { "patc --release" } else { "patc" }, &o);
    }
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "f.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        if st.status.success() {
            let o = Command::new("wasmtime").args(["run", "--dir=.", "f.wasm"]).current_dir(&dir).output().unwrap();
            same("wasm", &o);
        } else {
            eprintln!("no WASI toolchain: wasm skipped: {}", String::from_utf8_lossy(&st.stderr));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Figure.svg()` is the text `savefig` writes to an .svg file (a
/// notebook prints it).
#[test]
fn plot_svg_is_what_savefig_writes() {
    let dir = std::env::temp_dir().join(format!("pat_plot_svg_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let svg = with_slashes(dir.join("f.svg").display().to_string());
    let src = format!("\"\"\"Svg.\"\"\"\n\nfrom std.plot import Figure\nfrom std.fs import read_file\n\ndef main() throws IoError, ValueError:\n    \"\"\"Run.\n\n    throws IoError: the file.\n    throws ValueError: the figure.\n    \"\"\"\n    var fig = Figure(300, 200)\n    var ax = fig.add_axes()\n    ax.line([1.0, 2.0, 3.0], [1.0, 4.0, 9.0])\n    fig.attach(ax)\n    fig.savefig(\"{}\")\n    print(fig.svg() == read_file(\"{}\")?)\n", svg, svg);
    let file = dir.join("svg.pat");
    std::fs::write(&file, src).unwrap();
    for args in [&["run"][..], &["run", "--interp"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).arg(&file).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "true\n", "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A function compiled by an earlier snippet keeps its ABI when a later
/// snippet calls it without its body: a `var self` method that passes
/// `self` on takes the receiver's address (std.plot's `Figure.svg`, the
/// library compiled with the first snippet, called by a later one).
#[test]
fn repl_calls_earlier_code_at_its_abi() {
    let session = "print(0)\nfrom std.plot import Figure\nvar fig = Figure(320, 200)\nvar ax = fig.add_axes()\nax.line([1.0, 2.0, 3.0], [1.0, 4.0, 9.0])\nfig.attach(ax)\nprint(fig.svg().starts_with(\"<svg\"))\nprint(len(fig.svg()) > 500)\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat");
    use std::io::Write;
    child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut lines: Vec<String> = text.lines().skip(1).map(|l| l.replace(">>> ", "").replace("... ", "")).collect();
    lines.retain(|l| !l.trim().is_empty());
    assert_eq!(lines, vec!["0", "true", "true"], "{}", String::from_utf8_lossy(&out.stderr));
}

/// The REPL borrow-checks its top level like a program: `a = 1` then
/// `a += 1` is an error in the JIT REPL as in the interpreter and in a
/// file (`var a = 1` then `a += 1` works).
#[test]
fn repl_rejects_assign_to_immutable_binding() {
    let run = |args: &[&str], session: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("cannot run pat");
        use std::io::Write;
        child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let bad = "a = 1\na += 1\nprint(a)\n";
    let good = "var a = 1\na += 1\nprint(a)\n";
    for args in [&[][..], &["repl", "--interp"][..]] {
        let (_, err) = run(args, bad);
        assert!(err.contains("cannot assign to immutable binding `a` (bound in an earlier input)"), "{:?}: {}", args, err);
        assert!(err.contains("help: declare it with `var a = ...`"), "{:?}: {}", args, err);
        let (out, _) = run(args, good);
        assert!(out.contains("2"), "{:?}: {}", args, out);
    }
}

/// A REPL snippet sees the session as a file sees its module: `n = 7`
/// after an earlier `var n` assigns it (at the top level, in a block and
/// in a function body, as in a file), and a function compiled in a later
/// snippet takes its signatures (a throwing call in a list literal).
/// The JIT REPL and the interpreter's agree.
#[test]
fn repl_snippets_see_earlier_globals_and_signatures() {
    let run = |args: &[&str], session: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("cannot run pat");
        use std::io::Write;
        child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let session = concat!(
        "var n = 0\nn = 7\nn += 1\nprint(n)\n",
        "if n > 1:\n    n = 20\n\nprint(n)\n",
        "def set_n():\n    \"\"\"S.\"\"\"\n    n = 100\n\nset_n()\nprint(n)\n",
        "def f() -> float throws ValueError:\n    \"\"\"F.\"\"\"\n    raise ValueError(\"x\")\n\n",
        "def k() -> float:\n    \"\"\"K.\"\"\"\n    return 2.5\n\n",
        "def g(bad: bool) -> list[float] throws ValueError:\n    \"\"\"G.\"\"\"\n    if bad:\n        return [f()]\n    return [k()]\n\n",
        "print(g(false))\n",
        "try:\n    g(true)\nexcept ValueError:\n    print(\"caught\")\n\n",
    );
    for args in [&[][..], &["repl", "--interp"][..]] {
        let (out, err) = run(args, session);
        let lines: Vec<&str> = out.lines().map(|l| l.trim_start_matches(|c| c == '>' || c == '.' || c == ' ')).filter(|l| !l.is_empty() && !l.starts_with("pat ")).collect();
        assert_eq!(lines, ["8", "20", "100", "[2.5]", "caught"], "{:?}: {}\n{}", args, out, err);
        assert!(!err.contains("error"), "{:?}: {}", args, err);
    }
}

/// An error on an immutable binding names where it was bound and the
/// fix that is valid pat there: `var x = ...` for a binding, `for var`
/// for a loop variable, a local copy or a `var` parameter for a
/// parameter, `var self` for the receiver, a local copy for a `case`
/// or `except` binding. The same message in pat run, --interp and patc.
#[test]
fn immutable_binding_error_names_the_fix() {
    let dir = std::env::temp_dir().join(format!("pat_cli_immut_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let class = "class P:\n    \"\"\"P.\n\n    x: x.\n    \"\"\"\n\n    x: int\n";
    let cases: Vec<(String, &[&str])> = vec![
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    x = 1\n    print(x)\n    x = 2\n".to_string(),
            &["7:5", "cannot assign to immutable binding `x` (bound at line 5)", "help: declare it with `var x = ...` (line 5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    xs = [1]\n    xs.append(2)\n".to_string(),
            &["cannot call mutating method `append` on immutable binding `xs` (bound at line 5)", "help: declare it with `var xs = ...` (line 5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    xs = [1]\n    xs[0] = 2\n".to_string(),
            &["cannot index-assign to immutable binding `xs` (bound at line 5)", "help: declare it with `var xs = ...` (line 5)"],
        ),
        (
            format!("{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    p = P(1)\n    p.x = 2\n", class),
            &["cannot assign to field of immutable binding `p` (bound at line 14)", "help: declare it with `var p = ...` (line 14)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    for i in [1, 2]:\n        i += 1\n".to_string(),
            &["cannot mutate immutable binding `i` (bound at line 5)", "help: declare the loop variable with `for var i in ...` (line 5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    for i, x in enumerate([1, 2]):\n        i = x\n".to_string(),
            &["cannot assign to immutable binding `i` (bound at line 5)", "help: declare the loop variable with `for var i in ...` (line 5)"],
        ),
        // a parameter is not rebound: `n = ...` and `n += ...`
        (
            "def f(n: int) -> int:\n    \"\"\"F.\n\n    n: n.\n    returns: r.\n    \"\"\"\n    n = 2\n    return n\n".to_string(),
            &["9:5", "cannot assign to immutable binding `n` (a parameter)", "help: copy it into a local of another name (`var n2 = n`), or declare the parameter `n: var int` to change the caller's value"],
        ),
        (
            "def f(s: str) -> str:\n    \"\"\"F.\n\n    s: s.\n    returns: r.\n    \"\"\"\n    s += \"!\"\n    return s\n".to_string(),
            &["cannot mutate immutable binding `s` (a parameter)", "help: copy it into a local of another name (`var s2 = s`), or declare the parameter `s: var str` to change the caller's value"],
        ),
        (
            "def f(q: ptr[int], r: ptr[int]):\n    \"\"\"F.\n\n    q: q.\n    r: r.\n    \"\"\"\n    q = r\n".to_string(),
            &["cannot assign to immutable binding `q` (a parameter)", "`q: var ptr[int]`"],
        ),
        (
            "def f(n: int, p: list[int]):\n    \"\"\"F.\n\n    n: n.\n    p: p.\n    \"\"\"\n    p.append(n)\n".to_string(),
            &["cannot call mutating method `append` on a shared borrow of `p` (a parameter)", "help: copy it into a local of another name (`var p2 = p.clone()`), or declare the parameter `p: var list[int]` to change the caller's value"],
        ),
        (
            "def f(n: int, p: list[int]):\n    \"\"\"F.\n\n    n: n.\n    p: p.\n    \"\"\"\n    if n > 0:\n        p = [n]\n    p.append(n)\n".to_string(),
            &["cannot assign to immutable binding `p` (a parameter)", "help: copy it into a local of another name (`var p2 = p.clone()`), or declare the parameter `p: var list[int]` to change the caller's value"],
        ),
        (
            format!("{}\n    def set(self):\n        \"\"\"Set.\"\"\"\n        self.x = 2\n", class),
            &["cannot assign to field of a shared borrow of `self`", "help: take the receiver as `var self` in the method's signature"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    try:\n        print(1)\n    except ValueError as e:\n        e = ValueError(\"x\")\n".to_string(),
            &["cannot assign to immutable binding `e` (bound by `except ... as`)", "help: copy it into a local of another name: `var e2 = e`"],
        ),
    ];
    for (src, msgs) in &cases {
        std::fs::write(dir.join("im.pat"), format!("\"\"\"R.\"\"\"\n\n{}", src)).unwrap();
        let mut outs = Vec::new();
        for args in [&["run", "im.pat"][..], &["run", "--interp", "im.pat"][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            outs.push((format!("{:?}", args), String::from_utf8_lossy(&st.stderr).to_string()));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["im.pat", "-o", "imbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "patc: {}", src);
        outs.push(("patc".to_string(), String::from_utf8_lossy(&st.stderr).to_string()));
        for (mode, err) in &outs {
            for m in msgs.iter() {
                assert!(err.contains(m), "{}: want {:?} in\n{}", mode, m, err);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A function binds each name once (spec/ownership.md §2): a `var`
/// local, a loop variable, a `case` or `except` binding, a lambda's or a
/// comprehension's variable declared where the name is bound (a
/// parameter, the receiver, a local of this block or an enclosing one)
/// is an error naming the earlier binding, in pat run, --interp and
/// patc. Blocks that ended leave the name free (two `if` branches, two
/// loops in a row), `_` binds again, a built-in's or an imported name is
/// the local's silently, and a definition of the module's own name is a
/// warning naming its line: that program runs alike in every mode.
#[test]
fn one_binding_per_name_in_a_function_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_onebind_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let class = "class P:\n    \"\"\"P.\n\n    x: x.\n    \"\"\"\n\n    x: int\n";
    let cases: Vec<(String, &[&str])> = vec![
        (
            "def f(n: int) -> int:\n    \"\"\"F.\n\n    n: n.\n    returns: r.\n    \"\"\"\n    var n = n + 1\n    return n\n".to_string(),
            &["9:5", "`n` is already bound in this function (the parameter `n`)", "help: give this binding another name (`n2`)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    var x = 1\n    if x > 0:\n        var x = 2\n        print(x)\n".to_string(),
            &["7:9", "`x` is already bound in this function (bound at line 5:5)", "help: give this binding another name (`x2`)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    var i = 9\n    for i in range(2):\n        print(i)\n".to_string(),
            &["`i` is already bound in this function (bound at line 5:5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    v = Some(1)\n    match v:\n        case Some(v):\n            print(v)\n        case None:\n            pass\n".to_string(),
            &["`v` is already bound in this function (bound at line 5:5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    e = 1\n    try:\n        print(e)\n    except ValueError as e:\n        print(e)\n".to_string(),
            &["`e` is already bound in this function (bound at line 5:5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    x = 1\n    f = lambda x: x + 1\n    print(f(x))\n".to_string(),
            &["`x` is already bound in this function (bound at line 5:5)"],
        ),
        (
            "def main():\n    \"\"\"Run.\"\"\"\n    i = 3\n    print([i * 2 for i in range(i)])\n".to_string(),
            &["`i` is already bound in this function (bound at line 5:5)"],
        ),
        (
            format!("{}\n    def moved(self) -> int:\n        \"\"\"M.\n\n        returns: r.\n        \"\"\"\n        var self = P(1)\n        return self.x\n", class),
            &["`self` is already bound in this function (the receiver `self`)"],
        ),
    ];
    for (src, msgs) in &cases {
        std::fs::write(dir.join("sh.pat"), format!("\"\"\"R.\"\"\"\n\n{}", src)).unwrap();
        let mut outs = Vec::new();
        for args in [&["run", "sh.pat"][..], &["run", "--interp", "sh.pat"][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}: {}", args, src);
            outs.push((format!("{:?}", args), String::from_utf8_lossy(&st.stderr).to_string()));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["sh.pat", "-o", "shbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "patc: {}", src);
        outs.push(("patc".to_string(), String::from_utf8_lossy(&st.stderr).to_string()));
        for (mode, err) in &outs {
            for m in msgs.iter() {
                assert!(err.contains(m), "{}: want {:?} in\n{}", mode, m, err);
            }
        }
    }
    std::fs::write(dir.join("ok.pat"), SHADOW_OK).unwrap();
    let want = "1\n0\n1\n2\n3\n6\n6 [0.0, 1.0, 2.0] 10 3\n[0, 1] [0, 2]\n";
    let warning = "local `LIMIT` has the name of the module's constant `LIMIT` (line 5)";
    for args in [&["run", "ok.pat"][..], &["run", "--interp", "ok.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(st.status.success(), "{:?}: {}", args, err);
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}", args);
        assert!(err.contains(warning) && err.contains("ok.pat:24:5: warning"), "{:?}: {}", args, err);
        assert_eq!(err.matches("warning").count(), 1, "{:?}: {}", args, err);
    }
    for release in [false, true] {
        let mut args = vec!["ok.pat", "-o", "okbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(st.status.success(), "{}", err);
        assert!(err.contains(warning), "release {}: {}", release, err);
        let run = Command::new(dir.join("okbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release {}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SHADOW_OK: &str = r#""""Names a function may take: a built-in's, an imported one, its own module's (a warning)."""

from std.math import sqrt

LIMIT = 3

def total(xs: list[int]) -> int:
    """Doc.

    xs: numbers.
    returns: their sum.
    """
    var len = 0
    for x in xs:
        len += x
    return len

def capped(n: int) -> int:
    """Doc.

    n: a number.
    returns: twice it.
    """
    var LIMIT = n * 2
    return LIMIT

def roots(n: int) -> list[float]:
    """Doc.

    n: a count.
    returns: floats.
    """
    sqrt = [float(i) for i in range(n)]
    return sqrt

def main():
    """Main."""
    if LIMIT > 2:
        var x = 1
        print(x)
    else:
        var x = 2
        print(x)
    for i in range(2):
        print(i)
    for i in range(2, 4):
        print(i)
    var k = 0
    for _ in range(2):
        for _ in range(3):
            k += 1
    print(k)
    print(total([1, 2, 3]), roots(3), capped(5), LIMIT)
    print([j for j in range(2)], [j * 2 for j in range(2)])
"#;

/// `fn` is reserved only where a type is expected and inside `extern`
/// blocks (spec/grammar.md): a variable, a function, a parameter, a
/// field and a method may be named `fn`, beside function types and an
/// extern block's declarations, in every mode.
#[test]
fn fn_is_an_identifier_outside_extern() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fnid_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), FN_IDENT).unwrap();
    let want = "3 4\n10\n12\n7 8\n5\n";
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("fbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FN_IDENT: &str = r#""""fn as an identifier."""

extern "C":
    fn labs(x: int) -> int


class Box:
    """A box.

    fn: a number.
    """

    fn: int


class Step:
    """A step.

    n: its size.
    """

    n: int

    def fn(self) -> int:
        """The size plus one.

        returns: n + 1.
        """
        return self.n + 1


def fn(x: int) -> int:
    """Twice x.

    x: a number.
    returns: 2 * x.
    """
    return 2 * x


def inc(x: int) -> int:
    """Six more.

    x: a number.
    returns: x + 6.
    """
    return x + 6


def apply(fn: fn(int) -> int, x: int) -> int:
    """fn applied to x.

    fn: the function.
    x: its argument.
    returns: fn(x).
    """
    return fn(x)


def main():
    """Run."""
    var fn = 3
    print(fn, fn + 1)
    print(apply(lambda y: y * 10, 1))
    g: fn(int) -> int = inc
    print(apply(g, 6))
    b = Box(7)
    print(b.fn, Step(7).fn())
    unsafe:
        print(labs(-5))
"#;

/// Arithmetic panics on overflow in every build (spec/types.md): `+`,
/// `-`, `*`, unary `-` and `+=` on ints, the same panic in the
/// interpreter, the JIT and both compiled backends.
#[test]
fn int_overflow_panics_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_overflow_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        ("big = 3037000499\n    print(big * big)\n    print(big * big * 2)", "9223372030926249001\n"),
        ("m = -9223372036854775807 - 1\n    print(m)\n    print(-m)", "-9223372036854775808\n"),
        ("var x = 9223372036854775800\n    x += 7\n    print(x)\n    x += 1", "9223372036854775807\n"),
        ("y = -9223372036854775807\n    print(y - 1)\n    print(y - 2)", "-9223372036854775808\n"),
    ];
    for (i, (body, want)) in cases.iter().enumerate() {
        let file = format!("o{}.pat", i);
        std::fs::write(dir.join(&file), format!("\"\"\"Overflow.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    {}\n", body)).unwrap();
        for args in [&["run", "--interp", file.as_str()][..], &["run", file.as_str()][..]] {
            let (ok, out, err) = pat(&dir, args);
            assert!(!ok, "{:?} case {}: no panic", args, i);
            assert_eq!(out, *want, "{:?} case {}", args, i);
            assert!(err.contains("RuntimeError: integer overflow"), "{:?} case {}: {}", args, i, err);
        }
        for release in [false, true] {
            let mut args = vec![file.as_str(), "-o", "obin"];
            if release {
                args.push("--release");
            }
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join("obin")).current_dir(&dir).output().unwrap();
            assert!(!run.status.success(), "release={} case {}: no panic", release, i);
            assert_eq!(String::from_utf8_lossy(&run.stdout), *want, "release={} case {}", release, i);
            assert!(String::from_utf8_lossy(&run.stderr).contains("RuntimeError: integer overflow"), "release={} case {}", release, i);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `patc --target wasm` builds a WASI module that wasmtime runs with the
/// interpreter's output — 64-bit values in raw lists, dicts, fields and
/// ranges on a 32-bit target, and the overflow panic; a program using
/// what the target leaves out is refused with the feature named.
/// Skipped without the WASI toolchain (wasi-libc, lld, wasmtime).
#[test]
fn wasm_target_runs_like_the_interpreter() {
    if Command::new("wasmtime").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("no wasmtime: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_wasm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("w.pat"),
        r#""""Wide values on a 32-bit target."""

class P:
    """A point with raw fields.

    x: an integer coordinate
    y: a float coordinate
    """
    x: int
    y: float


def main():
    """Run."""
    big = 3037000499
    print(big * big, 2 ** 62, (-2) ** 63)
    var xs: list[int] = [1 << 40, -(1 << 50), 7]
    xs.append(9007199254740993)
    print(xs, xs[3] - 1)
    var d: dict[int, float] = {1 << 45: 0.5}
    d[-(1 << 61)] = 0.25
    print(d)
    r = range(-9000000000000000000, 9000000000000000000, 3000000000000000000)
    print(len(r), 3000000000000000000 in r, 3000000000000000001 in r, r[5])
    var p = P(1 << 52, 2.5)
    p.x = p.x + 1
    print(p.x, p.y)
    print(big * big * 2)
"#,
    )
    .unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "w.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        eprintln!("no WASI toolchain: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    let (_, want, want_err) = pat(&dir, &["run", "--interp", "w.pat"]);
    let run = Command::new("wasmtime").args(["run", "w.wasm"]).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    assert!(!run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stderr).lines().next(), want_err.lines().next());
    std::fs::write(
        dir.join("s.pat"),
        "\"\"\"Spawn.\"\"\"\n\ndef work() -> int:\n    \"\"\"Work.\"\"\"\n    return 1\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    t = spawn work()\n    print(t.join())\n",
    )
    .unwrap();
    // what WASI leaves out is refused with the feature named
    std::fs::write(
        dir.join("n.pat"),
        "\"\"\"Net.\"\"\"\n\nfrom std.net import listen\n\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: io.\n    \"\"\"\n    var l = listen(\"127.0.0.1\", 0)?\n    print(l.port())\n",
    )
    .unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["n.pat", "-o", "n.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    assert!(!st.status.success());
    let err = String::from_utf8_lossy(&st.stderr);
    assert!(err.contains("does not support std.net"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `patc --target wasm --web` links a browser-callable module: the program's
/// `export def`s and `malloc`/`free` are exported, and the functions
/// declared under `extern "env":` become `env` imports (the plain wasm
/// link GCs the exports and refuses the externs, pointing at --web); any
/// other undefined function stays a link error; run as a page runs it,
/// what an export prints reaches the host; --web without the wasm target
/// is refused. Skipped without the WASI toolchain and node.
#[test]
fn wasm_web_flag_exports_entry_points() {
    if Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("no node: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_wasm_webflag_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("w.pat"),
        r#""""A web entry point."""

extern "env":
    fn dom_probe(x: int) -> int

export def on_event(msg_id: int, payload: str) -> none:
    """Handle an event.

    msg_id: which message.
    payload: its text.
    """
    unsafe:
        var r = dom_probe(msg_id)
        print(f"probe {r} {payload}")

def main():
    """Setup."""
    print("setup")
"#,
    )
    .unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc"))
        .args(["w.pat", "-o", "w.wasm", "--target", "wasm", "--web"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        eprintln!("no WASI toolchain: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    // the exports and env imports are in the module
    let script = r#"const fs = require("fs");
WebAssembly.compile(fs.readFileSync("w.wasm")).then(m => {
  const ex = WebAssembly.Module.exports(m).map(e => e.name);
  const im = WebAssembly.Module.imports(m).filter(i => i.module === "env").map(i => i.name);
  console.log(ex.join(",") + "|" + im.join(","));
});"#;
    let out = Command::new("node").arg("-e").arg(script).current_dir(&dir).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (exports, imports) = text.trim().split_once('|').unwrap();
    for name in ["on_event", "malloc", "free"] {
        assert!(exports.split(',').any(|e| e == name), "export {} in {}", name, exports);
    }
    assert!(imports.split(',').any(|i| i == "dom_probe"), "env import in {}", imports);
    // without --web the same program is refused at its link (the extern is
    // not in WASI's libc) or GCs the export: --web is what makes it callable
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "plain.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let plain_ok = st.status.success();
    if plain_ok {
        let script = r#"const fs = require("fs");
WebAssembly.compile(fs.readFileSync("plain.wasm")).then(m => {
  console.log(WebAssembly.Module.exports(m).map(e => e.name).join(","));
});"#;
        let out = Command::new("node").arg("-e").arg(script).current_dir(&dir).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(!text.contains("on_event"), "plain wasm link keeps no on_event export: {}", text);
    } else {
        // the refusal points at --web for the host's functions
        assert!(String::from_utf8_lossy(&st.stderr).contains("--web"), "{}", String::from_utf8_lossy(&st.stderr));
    }
    // run it as a page would: `_start` (main's setup), then an event whose
    // payload the host writes with the module's malloc; what the event
    // prints reaches the host (flushed when the export returns)
    let run = r#"const fs = require("fs");
const { WASI } = require("wasi");
const wasi = new WASI({ version: "preview1", returnOnExit: true, args: ["w"], env: {} });
let inst;
const env = new Proxy({}, { get: (_, k) => k === "__wasm_first_page_end" ? new WebAssembly.Global({ value: "i32" }, 65536) : (k === "dom_probe" ? (x) => x * 10 : undefined) });
WebAssembly.instantiate(fs.readFileSync("w.wasm"), { wasi_snapshot_preview1: wasi.wasiImport, env }).then(r => {
  inst = r.instance;
  wasi.start(inst);
  const bytes = Buffer.from("hi\0");
  const p = inst.exports.malloc(bytes.length);
  new Uint8Array(inst.exports.memory.buffer, p, bytes.length).set(bytes);
  inst.exports.on_event(7n, BigInt(p));
  inst.exports.free(p);
});"#;
    let out = Command::new("node").arg("--no-warnings").arg("-e").arg(run).current_dir(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "setup\nprobe 70 hi\n");
    // only `extern "env":` functions become imports: another undefined
    // C function is still a link error
    std::fs::write(
        dir.join("c.pat"),
        "\"\"\"C.\"\"\"\n\nextern \"C\":\n    fn no_such_c_function(x: int) -> int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        print(no_such_c_function(1))\n",
    )
    .unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["c.pat", "-o", "c.wasm", "--target", "wasm", "--web"]).current_dir(&dir).output().unwrap();
    assert!(!st.status.success());
    assert!(String::from_utf8_lossy(&st.stderr).contains("no_such_c_function"), "{}", String::from_utf8_lossy(&st.stderr));
    // --web is the wasm target's
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "w.bin", "--web"]).current_dir(&dir).output().unwrap();
    assert!(!st.status.success());
    assert!(String::from_utf8_lossy(&st.stderr).contains("--target wasm"), "{}", String::from_utf8_lossy(&st.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// On wasm, generators, tasks, channels, par_map and async run on the
/// runtime's contexts (asyncify), a task's panic re-panics at its join
/// as natively, and an `extern` C function links against WASI's libc
/// (`int` is C's 32-bit `long` there): the interpreter's output. Skipped
/// without the WASI toolchain or Binaryen's wasm-opt.
#[test]
fn wasm_target_runs_coroutines_and_externs() {
    if Command::new("wasmtime").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true)
        || Command::new("wasm-opt").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true)
    {
        eprintln!("no wasmtime or wasm-opt: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_wasm_coro_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("c.pat"), WASM_CORO).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["c.pat", "-o", "c.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        eprintln!("no WASI toolchain: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    let (_, want, want_err) = pat(&dir, &["run", "--interp", "c.pat"]);
    assert!(want.ends_with("joined\n"), "{}", want);
    let run = Command::new("wasmtime").args(["run", "c.wasm"]).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    assert!(!run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stderr).lines().last(), want_err.lines().last());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The browser host (runtime/web/pat_wasi.js), run by Node through
/// runtime/web/run_node.mjs: arguments, standard input, files written,
/// appended, renamed and listed in its in-memory file system, a file read
/// from the directory, standard error and the exit status as in the
/// interpreter. Skipped without Node or the WASI toolchain.
#[test]
fn wasm_runs_in_the_browser_host() {
    if Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("no node: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_wasm_web_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.pat"), WASM_WEB).unwrap();
    std::fs::write(dir.join("given.txt"), "hello\n").unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "w.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        eprintln!("no WASI toolchain: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    let run = |args: &[&str]| {
        let _ = std::fs::remove_dir_all(dir.join("d"));
        let _ = std::fs::remove_file(dir.join("a.txt"));
        let mut child = Command::new(args[0]).args(&args[1..]).current_dir(&dir)
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
            .spawn().unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"1\n2\n39\n").unwrap();
        let o = child.wait_with_output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    let pat_bin = env!("CARGO_BIN_EXE_pat");
    let want = run(&[pat_bin, "run", "--interp", "w.pat", "x", "-y"]);
    assert_eq!(want.0, Some(3), "{:?}", want);
    assert!(want.1.contains("sum 42") && want.1.contains("hello"), "{:?}", want);
    let host = concat!(env!("CARGO_MANIFEST_DIR"), "/runtime/web/run_node.mjs");
    let got = run(&["node", host, "w.wasm", "x", "-y"]);
    assert_eq!(got, want);
    // the program's writes stayed in the host's memory
    assert!(!dir.join("d").exists() && !dir.join("a.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

const WASM_WEB: &str = r#""""The browser host's calls: arguments, input, files, directories, exit."""

from std.args import argv
from std.fs import open, read_file, write_file, mkdir, makedirs, rename, list_dir, remove, exists, is_dir, file_size


def main() -> int:
    """Exercise the host.

    returns: the status.
    """
    print("args", argv())
    var total = 0
    while true:
        var line = read_line().unwrap()
        if line == "":
            break
        total += int(line)
    print("sum", total)
    write_file("a.txt", "one\n").unwrap()
    var f = open("a.txt", "a").unwrap()
    f.write("two\n").unwrap()
    f.close()
    print(read_file("a.txt").unwrap().split("\n"))
    print("size", file_size("a.txt").unwrap())
    mkdir("d").unwrap()
    makedirs("d/e/f").unwrap()
    rename("a.txt", "d/b.txt").unwrap()
    print(list_dir("d").unwrap(), is_dir("d/e"), exists("a.txt"))
    print(read_file("given.txt").unwrap().trim())
    print(read_file("missing.txt").is_err())
    remove("d/b.txt").unwrap()
    print(list_dir("d").unwrap())
    eprint("to stderr")
    exit(3)
    return 0
"#;

/// std.bgzf against htslib 1.19 (tests/data/bgzf, made by its make.sh
/// with bgzip and tabix): 12 tabix region queries give tabix's lines
/// (their count and SHA-256), the whole file reads back alike, `seek` to
/// a line's virtual offset and `seek_offset` to an uncompressed offset
/// (through the .gzi index) land where they should — in the interpreter,
/// the JIT and both compiled backends.
#[test]
fn bgzf_random_access_and_tabix_match_htslib_in_every_mode() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let expected = std::fs::read_to_string(root.join("tests/data/bgzf/expected.txt")).unwrap();
    let mut want = expected.clone();
    want.push_str("true true\ntrue true\ntrue\ncannot open tests/data/bgzf/t.vcf.gz.tbi.missing\n");
    let prog = "tests/data/bgzf/check.pat";
    for args in [vec!["run", "--interp", prog], vec!["run", prog]] {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(&args).current_dir(root).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&o.stderr));
    }
    for release in [false, true] {
        let exe = std::env::temp_dir().join(format!("pat_cli_bgzf_{}_{}", std::process::id(), release));
        let mut a = vec![prog.to_string(), "-o".to_string(), exe.display().to_string()];
        if release {
            a.push("--release".to_string());
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(root).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(&exe).current_dir(root).output().unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
    }
}

/// std.csv's csv_reader (runtime/std/csvreader.pat, every mode) gives
/// read_csv's records on awkward files — blank lines, quoted fields over
/// several lines, doubled quotes, CRLF ends inside and outside quotes, a
/// stray quote mid-field, a quote never closed, no final newline, an
/// empty file — and each record's first line number.
#[test]
fn csv_reader_streams_read_csvs_records_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/csv/reader.pat")).unwrap();
    let dir = std::env::temp_dir().join(format!("pat_cli_csvreader_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("r.pat"), src).unwrap();
    let want = "0 true 2 [1, 2]\n1 true 2 [1, 4]\n2 true 2 [1, 3]\n3 true 2 [1, 2]\n4 true 2 [1, 2]\n5 true 1 [1]\n6 true 1 [1]\n7 true 0 []\ntrue\n";
    for args in [vec!["run", "--interp", "r.pat"], vec!["run", "r.pat"]] {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(&args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&o.stderr));
    }
    for release in [false, true] {
        let mut a = vec!["r.pat", "-o", "r"];
        if release {
            a.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(dir.join("r")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// read_df on text beyond ASCII (tests/data/csv/nonascii.pat): its
/// cells are read_csv's fields for files of 1 to 20,000 records whose
/// fields hold 2-, 3- and 4-byte characters, quoted over two lines or
/// not, all columns or one, in every mode (the chunks are byte ranges,
/// the file's length is its byte length).
#[test]
fn read_df_reads_text_beyond_ascii_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/csv/nonascii.pat")).unwrap();
    let dir = std::env::temp_dir().join(format!("pat_cli_nonascii_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("n.pat"), src).unwrap();
    let mut want = String::new();
    for rows in [1, 3, 40, 1000, 20000] {
        for quoted in [false, true] {
            for only in [0, 1] {
                want.push_str(&format!("{} {} {} {} true\n", rows, quoted, only, rows));
            }
        }
    }
    for args in [vec!["run", "--interp", "n.pat"], vec!["run", "n.pat"]] {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(&args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&o.stderr));
    }
    for release in [false, true] {
        let mut a = vec!["n.pat", "-o", "n"];
        if release {
            a.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(dir.join("n")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Summation as the references do it: `sum` of a list of floats is
/// Python's compensated sum, `a.sum()` of float and float32 arrays and
/// `a.mean()` NumPy's pairwise sum — tests/data/sum/sums.pat prints them
/// for 147 sizes (to 100,003 elements; magnitudes 1e-6 to 1e6) and
/// tests/data/sum/expected.txt holds Python 3.15's and NumPy 2.5's
/// (tools/sum_refs.py): the same digits in the interpreter, the JIT and
/// both compiled backends.
#[test]
fn sums_give_pythons_and_numpys_digits_in_every_mode() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let want = std::fs::read_to_string(root.join("tests/data/sum/expected.txt")).unwrap();
    let prog = "tests/data/sum/sums.pat";
    for args in [vec!["run", "--interp", prog], vec!["run", prog]] {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(&args).current_dir(root).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&o.stderr));
    }
    for release in [false, true] {
        let exe = std::env::temp_dir().join(format!("pat_cli_sums_{}_{}", std::process::id(), release));
        let mut a = vec![prog.to_string(), "-o".to_string(), exe.display().to_string()];
        if release {
            a.push("--release".to_string());
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(root).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(&exe).current_dir(root).output().unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
    }
}

/// `s += t` and `s = s + t` append in place when s is a local whose
/// string has no other holder (runtime pat_str_append): no copy, list,
/// dict, tuple, capture or loop variable sees the change, a `var`
/// parameter's caller does, `s += s` and non-ASCII text stay right —
/// the compiled modes print what the interpreter (which copies) prints.
#[test]
fn string_appends_in_place_show_through_no_alias() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let prog = "tests/data/str/append.pat";
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(root).output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let want = run(&["run", "--interp", prog]);
    assert!(want.contains("abcccd") && want.contains("[x, y] [x!, y!]"), "{}", want);
    assert_eq!(run(&["run", prog]), want);
    for release in [false, true] {
        let exe = std::env::temp_dir().join(format!("pat_cli_append_{}_{}", std::process::id(), release));
        let mut a = vec![prog.to_string(), "-o".to_string(), exe.display().to_string()];
        if release {
            a.push("--release".to_string());
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(root).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let o = Command::new(&exe).output().unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "release={}", release);
    }
}

/// `s += c` of a char is `s += str(c)`: every alias keeps its string, and
/// a compiled program appends in place (a million appends that each copied
/// the string would take minutes).
#[test]
fn a_char_is_appended_in_place_in_every_mode() {
    let src = r#""""Appends of a char."""

class Named:
    """A holder.

    text: its text.
    """
    text: str

def grown(s: str, c: char) -> str:
    """s and c, s left as it is.

    s: the text.
    c: the char.
    returns: the text of both.
    """
    var t = s
    t += c
    t += c
    return t

def main():
    """Append."""
    var s = "a"
    var before = s
    for c in "bé\U0001F600":
        s += c
    var held = [s]
    s += 'z'
    s += s[0]
    print(before, held[0], s, len(s), grown(s, '!'), s)
    var n = Named("n")
    n.text += 'x'
    var row = ["r"]
    row[0] += 'y'
    print(n.text, row)
    var many = ""
    for i in range(COUNT):
        many += 'x'
        many += 'é'
    print(len(many), many.ends_with("xé"))
"#;
    let want = |n: u32| format!("a abé\u{1F600} abé\u{1F600}za 6 abé\u{1F600}za!! abé\u{1F600}za\nnx [ry]\n{} true\n", 2 * n);
    runs_in_every_mode("char_append", &src.replace("COUNT", "100"), &want(100));
    let dir = std::env::temp_dir().join(format!("pat_cli_char_append_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.pat"), src.replace("COUNT", "500000")).unwrap();
    let (ok, out, err) = pat_within(&dir, &["run", "a.pat"], 60);
    assert!(ok && out == want(500000), "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

const WASM_CORO: &str = r#""""Coroutines on wasm."""

from std.future import gather, sleep
from std.sync import Channel

extern "C":
    fn strlen(s: str) -> int


def squares(n: int) -> Iterator[int]:
    """The squares below n.

    n: how many.
    returns: the squares.
    """
    for i in range(n):
        yield i * i


def produce(ch: Channel[int], n: int) -> int:
    """Send 0..n, then close.

    ch: the channel.
    n: how many.
    returns: n.
    """
    for i in range(n):
        ch.send(i)
    ch.close()
    return n


async def later(x: int) -> int:
    """x after a short sleep.

    x: the value.
    returns: x.
    """
    await sleep(0.001)
    return x


def boom() -> int:
    """Panic.

    returns: never.
    """
    var xs: list[int] = []
    return xs[3]


def main():
    """Run."""
    print(list(squares(5)))
    var ch: Channel[int] = Channel(2)
    var t = spawn produce(ch, 5)
    var total = 0
    var more = true
    while more:
        match ch.recv():
            case Some(v):
                total += v
            case None:
                more = false
    print(total, t.join())
    print(par_map([1, 2, 3], lambda x: x * 10))
    var fs: list[Future[int]] = [later(1), later(2)]
    print(block_on(gather(fs)))
    unsafe:
        print(strlen("hello"))
    var b = spawn boom()
    print("joined")
    b.join()
"#;

/// `--target x86_64-linux`: an unknown target and a library are refused
/// with the targets named; with the target's sysroot (tools/sysroot.sh),
/// both backends build a Linux x86-64 executable (its ELF header says
/// so). Running it needs a Linux machine: tools/cross_sweep.sh. Skipped
/// without a sysroot, and on an x86-64 Linux host (the target is the
/// host there).
#[test]
fn cross_target_builds_a_linux_executable() {
    let dir = std::env::temp_dir().join(format!("pat_cli_cross_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("x.pat"),
        "\"\"\"Cross.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var t = spawn sum([i * i for i in range(10)])\n    print(\"sum\", await t)\n",
    )
    .unwrap();
    let patc = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_patc")).args(args).current_dir(&dir).output().unwrap();
    let st = patc(&["x.pat", "-o", "xbin", "--target", "sparc-solaris"]);
    assert!(!st.status.success());
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    assert!(err.contains("unknown target 'sparc-solaris'") && err.contains("x86_64-linux"), "{}", err);
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("the host is x86_64 Linux: skipped");
        return;
    }
    let st = patc(&["x.pat", "-o", "xbin", "--target", "x86_64-linux"]);
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && err.contains("no sysroot") {
        eprintln!("no x86_64 Linux sysroot: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    let st = patc(&["x.pat", "-o", "xrel", "--target", "x86_64-linux", "--release"]);
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    // a program using TLS links mbedTLS's archive built for the target
    // (fixed bug: macOS's ar left the ELF objects out, and the link
    // missed pat_tls_client and the others)
    std::fs::write(
        dir.join("h.pat"),
        "\"\"\"Cross TLS.\"\"\"\n\nfrom std.http import http_get\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: the fetch failed.\n    \"\"\"\n    print(len(block_on(http_get(\"https://example.org/\"))))\n",
    )
    .unwrap();
    for rel in [&[][..], &["--release"][..]] {
        let out = if rel.is_empty() { "hbin" } else { "hrel" };
        let st = patc(&[&["h.pat", "-o", out, "--target", "x86_64-linux"][..], rel].concat());
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
    }
    for exe in ["xbin", "xrel", "hbin", "hrel"] {
        let b = std::fs::read(dir.join(exe)).unwrap();
        assert_eq!(&b[..4], b"\x7fELF", "{} is not ELF", exe);
        // e_machine: 62, x86-64
        assert_eq!(u16::from_le_bytes([b[18], b[19]]), 62, "{} is not x86-64", exe);
    }
    let st = patc(&["x.pat", "-o", "x.so", "--target", "x86_64-linux", "--lib"]);
    assert!(!st.status.success());
    assert!(String::from_utf8_lossy(&st.stderr).contains("--lib and --pymodule do not apply"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--target x86_64-freebsd`: with a FreeBSD sysroot (`tools/sysroot.sh
/// --freebsd <release>`), both backends build a FreeBSD x86-64
/// executable, a program on TLS included (its ELF header says FreeBSD,
/// its note the sysroot's release). Running it needs a FreeBSD machine:
/// TARGET=x86_64-freebsd tools/cross_sweep.sh. Skipped without a sysroot.
#[test]
fn cross_target_builds_a_freebsd_executable() {
    let dir = std::env::temp_dir().join(format!("pat_cli_cross_freebsd_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("x.pat"),
        "\"\"\"Cross.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var t = spawn sum([i * i for i in range(10)])\n    print(\"sum\", await t)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("h.pat"),
        "\"\"\"Cross TLS.\"\"\"\n\nfrom std.http import http_get\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: the fetch failed.\n    \"\"\"\n    print(len(block_on(http_get(\"https://example.org/\"))))\n",
    )
    .unwrap();
    let patc = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_patc")).args(args).current_dir(&dir).output().unwrap();
    let st = patc(&["x.pat", "-o", "xbin", "--target", "x86_64-freebsd"]);
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && err.contains("no sysroot") {
        assert!(err.contains("tools/sysroot.sh --freebsd"), "{}", err);
        eprintln!("no x86_64 FreeBSD sysroot: skipped ({})", err.trim());
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert!(st.status.success(), "{}", err);
    for (src, out, rel) in [("x.pat", "xrel", true), ("h.pat", "hbin", false), ("h.pat", "hrel", true)] {
        let mut args = vec![src, "-o", out, "--target", "x86_64-unknown-freebsd"];
        if rel {
            args.push("--release");
        }
        let st = patc(&args);
        assert!(st.status.success(), "{}: {}", out, String::from_utf8_lossy(&st.stderr));
    }
    for exe in ["xbin", "xrel", "hbin", "hrel"] {
        let b = std::fs::read(dir.join(exe)).unwrap();
        assert_eq!(&b[..4], b"\x7fELF", "{} is not ELF", exe);
        // EI_OSABI: 9, FreeBSD; e_machine: 62, x86-64
        assert_eq!(b[7], 9, "{} is not for FreeBSD", exe);
        assert_eq!(u16::from_le_bytes([b[18], b[19]]), 62, "{} is not x86-64", exe);
        // the ABI note names the sysroot's release (crt1.o's, and clang's
        // triple carries the same)
        assert!(b.windows(8).any(|w| w == b"FreeBSD\0"), "{} has no FreeBSD note", exe);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A global built by a comprehension, a local named like a type, a
/// `tuple[...]` return, `int(c)` of a char, and a comparison whose error
/// path cannot return: the same output in the interpreter, the JIT and
/// both compiled backends (found porting pystone).
#[test]
fn globals_from_comprehensions_and_shadowed_type_names() {
    let dir = std::env::temp_dir().join(format!("pat_cli_globals_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("g.pat"),
        r#""""Globals."""

var Grid: list[list[int]] = [[i * j for j in range(3)] for i in range(3)]


def pair(x: int) -> tuple[int, str]:
    """A pair.

    x: a number
    returns: the number and a letter
    """
    var Result = x + int('a')
    return (Result, "z")


def later(a: str, b: str) -> bool:
    """Compare.

    a: one
    b: another
    returns: whether a sorts after b
    """
    if a > b:
        return true
    else:
        return false


def main():
    """Run."""
    print(Grid[2][2], pair(1), later("b", "a"))
"#,
    )
    .unwrap();
    let want = "4 (98, z) true\n";
    for args in [&["run", "g.pat"][..], &["run", "--interp", "g.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["g.pat", "-o", "gbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("gbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `std.time.perf_counter()`: a monotonic clock in seconds, in the
/// interpreter, the JIT and both compiled backends.
#[test]
fn perf_counter_is_monotonic_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_time_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("t.pat"),
        "\"\"\"Timing.\"\"\"\n\nfrom std.time import perf_counter\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    start = perf_counter()\n    var n = 0\n    for i in range(1000):\n        n += i\n    elapsed = perf_counter() - start\n    print(n, elapsed >= 0.0, elapsed < 5.0)\n",
    )
    .unwrap();
    let want = "499500 true true\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["t.pat", "-o", "tbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Compile-time value parameters: one instance per value, the same
/// output in the interpreter, the JIT and both compiled backends; a
/// constant assert that fails is a compile error naming the values.
#[test]
fn value_parameters_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_values_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""Value parameters."""


def count[K: int](seq: str) -> int:
    """Count k-mers.

    seq: the sequence
    returns: the number of k-mers
    """
    assert K > 0 and K <= 32
    return len(seq) - K + 1


def mask[K: uint8]() -> uint64:
    """The mask of a K-mer's bits.

    returns: 2K ones
    """
    if K == 32:
        return 0xFFFF_FFFF_FFFF_FFFF
    return (uint64(1) << (2 * uint64(K))) - 1


def both[K: int](seq: str) -> int:
    """K-mers and (K+1)-mers.

    seq: the sequence
    returns: the sum of both counts
    """
    return count[K](seq) + count[K + 1](seq)


def main():
    """Run."""
    print(count[3]("ACGTA"), count[1]("ACG"), both[2]("ACGTA"), mask[4](), mask[32]())
"#;
    std::fs::write(dir.join("v.pat"), src).unwrap();
    std::fs::write(dir.join("bad.pat"), src.replace("count[1](\"ACG\")", "count[40](\"ACG\")")).unwrap();
    let want = "3 3 7 255 18446744073709551615\n";
    for args in [&["run", "v.pat"][..], &["run", "--interp", "v.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["v.pat", "-o", "vbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("vbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release={}", release);
    }
    let (ok, _, err) = pat(&dir, &["run", "--interp", "bad.pat"]);
    assert!(!ok);
    assert!(err.contains("bad.pat:10:5: error: assert failed at compile time (with K = 40)"), "{}", err);
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["bad.pat", "-o", "badbin"]).current_dir(&dir).output().unwrap();
    assert!(!st.status.success());
    assert!(String::from_utf8_lossy(&st.stderr).contains("assert failed at compile time (with K = 40)"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.math in the interpreter, the JIT and both compiled backends; a
/// program's own function named like a builtin (`argv`) is the one
/// called in every mode.
#[test]
fn std_math_and_shadowed_builtins_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_math_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("m.pat"),
        r#""""std.math."""

from std.math import sqrt, log, sin, pi


extern "C":
    fn cos(x: float) -> float


def argv() -> int:
    """A program's own argv.

    returns: 1
    """
    return 1


def main():
    """Run."""
    e = 3
    print(sqrt(2.0), log(9.0) / log(3.0), sin(pi / 2.0), floor(-2.5), hypot(3.0, 4.0), isnan(nan))
    print(argv(), e, tau / pi)
    print(ceil(-2.5), trunc(-2.5), atan2(1.0, 1.0) * 4.0, isnan(1.0), isinf(-inf), isinf(nan), isfinite(inf), isfinite(nan), isfinite(-3.0))
    unsafe:
        print(cos(0.0))
"#,
    )
    .unwrap();
    let want = "1.4142135623730951 2.0 1.0 -3.0 5.0 true\n1 3 2.0\n-2.0 -2.0 3.141592653589793 false true false false false true\n1.0\n";
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for release in [false, true] {
        let mut args = vec!["m.pat", "-o", "mbin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("mbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `pat test`: every `test_*` function runs as the entry of its own
/// process, in the JIT and the interpreter alike; a failed assert, a
/// panic and an escaping error each fail one test and show its output;
/// a project's files are found without naming them.
/// The `[build]` section of pat.toml drives the build: with
/// `no_overflow_checks = "true"` and `release = "true"`, a plain
/// `pat build` (no flags) produces a release binary whose int64 overflow
/// wraps (exit code 0), where a default build panics (exit 1).
#[test]
fn manifest_build_section_drives_pat_build() {
    let base = std::env::temp_dir().join(format!("pat_cli_build_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let (ok, _, err) = pat(&base, &["new", "app"]);
    assert!(ok, "{}", err);
    let app = base.join("app");
    std::fs::write(
        app.join("src/main.pat"),
        r#""""Overflow."""

def main() -> int:
    """int64 max + 1.

    returns: the wrapped result (exit code = its low byte, 0).
    """
    var x: int = 9223372036854775807
    return x + 1
"#,
    )
    .unwrap();
    // default: checked, panics (exit 1)
    let (ok, _, _) = pat(&app, &["build"]);
    assert!(ok);
    let bin = app.join("target/debug/app");
    let out = std::process::Command::new(&bin).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "default build should panic on overflow");
    // with [build]: release + no_overflow_checks, no CLI flags needed
    std::fs::write(
        app.join("pat.toml"),
        "[package]\nname = \"app\"\nentry = \"src/main.pat\"\n\n[build]\nrelease = \"true\"\nno_overflow_checks = \"true\"\n",
    )
    .unwrap();
    let (ok, _, err) = pat(&app, &["build"]);
    assert!(ok, "{}", err);
    let bin = app.join("target/release/app");
    assert!(bin.with_extension(std::env::consts::EXE_EXTENSION).exists(), "manifest release = true should build to target/release");
    let out = std::process::Command::new(&bin).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "manifest no_overflow_checks should wrap");
    // pat run honors it too
    let (ok, _, err) = pat(&app, &["run"]);
    assert!(ok, "{}", err);
    let _ = std::fs::remove_dir_all(&base);
}

/// A file's tests from one compile: each in its own forked process, its
/// output and its outcome its own (a crash ends only its test); a file
/// with a `main` of its own runs a compile a test, as the interpreter does.
#[test]
fn test_runner_compiles_a_file_once() {
    let base = std::env::temp_dir().join(format!("pat_cli_batch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let tests = r#""""Tests run from one compile."""

extern "C":
    fn abort()


def test_a():
    """Passes."""
    print("out a")


def test_b():
    """A failed assert."""
    print("out b")
    assert 1 == 2, "b broke"


def test_c():
    """Killed by a signal."""
    unsafe:
        abort()


def test_d() throws IoError, ValueError:
    """Passes, after the crash.

    throws IoError: never.
    throws ValueError: never.
    """
    print("out d")
"#;
    std::fs::write(base.join("batch_test.pat"), tests).unwrap();
    let with_main = format!("{}\n\ndef main():\n    \"\"\"Its own.\"\"\"\n    print(\"main\")\n", tests);
    std::fs::write(base.join("main_test.pat"), with_main).unwrap();
    for args in [&["test", "batch_test.pat"][..], &["test", "main_test.pat"][..], &["test", "--interp", "batch_test.pat"][..]] {
        let (ok, out, _) = pat(&base, args);
        assert!(!ok, "{:?}: {}", args, out);
        let f = args.last().unwrap();
        for line in [
            format!("{}::test_a ... ok", f),
            format!("{}::test_b ... FAILED", f),
            format!("{}::test_c ... FAILED", f),
            format!("{}::test_d ... ok", f),
            format!("---- {}::test_b ----\nout b\npanic: b broke", f),
            // Linux adds " (core dumped)" where core dumps are on
            KILLED.to_string(),
            "2 passed, 2 failed".to_string(),
        ] {
            assert!(out.contains(&line), "{:?}: missing {:?} in\n{}", args, line, out);
        }
        // a passing test's output is not shown; a failing one's is its own
        assert!(!out.contains("out a") && !out.contains("out d") && !out.contains("\nmain\n"), "{:?}: {}", args, out);
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn test_runner_in_both_modes() {
    let base = std::env::temp_dir().join(format!("pat_cli_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let (ok, _, err) = pat(&base, &["new", "app"]);
    assert!(ok, "{}", err);
    let app = base.join("app");
    std::fs::write(
        app.join("calc_test.pat"),
        r#""""Tests."""


def add(a: int, b: int) -> int:
    """Add.

    a: one
    b: another
    returns: the sum
    """
    return a + b


def fail(s: str) throws IoError:
    """Raise.

    s: the message
    throws IoError: always.
    """
    raise IoError(s)


def test_add():
    """Passes."""
    assert add(2, 2) == 4


def test_assert():
    """A failed assert."""
    print("before")
    assert add(2, 2) == 5, "two and two"


def test_panic():
    """An index out of bounds."""
    var xs: list[int] = []
    print(xs[3])


def test_raises() throws IoError:
    """An escaping error.

    throws IoError: always.
    """
    fail("escaped")


def test_big():
    """A uint64 literal above 2^63, in the test's own body."""
    var x: uint64 = 14267188828452192565
    assert x == 0xC5FF3CA60F508135
    assert str(x) == "14267188828452192565"
"#,
    )
    .unwrap();
    for mode in [&["test"][..], &["test", "--interp"][..]] {
        let (ok, out, _) = pat(&app, mode);
        let out = with_slashes(out);
        assert!(!ok, "{:?}: {}", mode, out);
        for line in [
            "calc_test.pat::test_add ... ok",
            "calc_test.pat::test_big ... ok",
            "calc_test.pat::test_assert ... FAILED",
            "calc_test.pat::test_panic ... FAILED",
            "calc_test.pat::test_raises ... FAILED",
            "tests/test_main.pat::test_hello ... ok",
            "before\npanic: two and two",
            "panic: IndexError: list index out of bounds",
            "error: IoError: escaped",
            "3 passed, 3 failed",
        ] {
            assert!(out.contains(line), "{:?}: missing {:?} in\n{}", mode, line, out);
        }
    }
    // one file named; a test with a parameter is a load error
    let (ok, out, _) = pat(&app, &["test", "src/main.pat"]);
    assert!(ok, "{}", out);
    assert!(out.contains("0 passed, 0 failed"), "{}", out);
    std::fs::write(app.join("bad.pat"), "\"\"\"Bad.\"\"\"\n\n\ndef test_x(n: int):\n    \"\"\"Takes one.\n\n    n: a number\n    \"\"\"\n    assert n > 0\n").unwrap();
    let (ok, out, _) = pat(&app, &["test", "bad.pat"]);
    assert!(!ok);
    assert!(out.contains("bad.pat ... ERROR") && out.contains("takes no parameters"), "{}", out);
    // a test calling a method a std module defines in pat, and a builtin
    std::fs::write(app.join("d.csv"), "x,y\n1,2\n3,4\n").unwrap();
    std::fs::write(
        app.join("std_test.pat"),
        "\"\"\"Std.\"\"\"\n\nfrom std.dataframe import read_df\n\n\ndef test_schema() throws IoError, ValueError:\n    \"\"\"A DataFrame method.\n\n    throws IoError: no file.\n    throws ValueError: bad CSV.\n    \"\"\"\n    var df = read_df(\"d.csv\")\n    assert df.schema().len() == 2\n    assert max([1, 5, 2]) == 5\n",
    )
    .unwrap();
    for mode in [&["test", "std_test.pat"][..], &["test", "--interp", "std_test.pat"][..]] {
        let (ok, out, _) = pat(&app, mode);
        let out = with_slashes(out);
        assert!(ok && out.contains("std_test.pat::test_schema ... ok"), "{:?}: {}", mode, out);
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// std.csv, std.re and std.gzip: the same output in the interpreter, the
/// JIT and both compiled backends, the same files written (gzip, BGZF),
/// and the edge cases (quoting, empty matches, a bad separator) alike
/// (a GzFile used in the wrong mode: `fault_channel_in_every_mode`).
#[test]
fn csv_regex_gzip_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_sci_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""CSV, regex and gzip."""

from std.csv import csv_split, csv_join, read_csv, write_csv
from std.re import regex
from std.gzip import gz_open


def main() throws IoError, ValueError:
    """Run.

    throws IoError: a file failed.
    throws ValueError: a pattern is invalid.
    """
    print(csv_split("a,\"b,c\",\"say \"\"hi\"\"\",", ','), csv_split("x\ty\t\tz\r\n", '\t'), csv_split("", ','))
    print(csv_join(["plain", "with,comma", "quote\"d", "line\nbreak"], ','))
    write_csv("t.csv", [["id", "name"], ["1", "Ada, Countess"], ["2", "multi\nline"]], ',')?
    rows = read_csv("t.csv", ',')?
    print(len(rows), rows[2][1] == "multi\nline", rows[1])
    r = regex("([ACGT]+)-([0-9]+)")?
    print(r.matches("read ACGT-42 ok"), r.matches("nothing"), r.find("x GG-7 y TT-9"), r.find("none"))
    print(r.groups("x GG-7 y"), regex("(a)|(b)")?.groups("b"), r.find_all("GG-7 TT-9 A-1"))
    print(r.replace("GG-7 and TT-9", "\\2:\\1 \\\\"), regex("x*")?.replace("abc", "-"), regex("x*")?.replace("xa", "-"))
    print(regex("[,;] *")?.split("a, b;c"), regex("x*")?.split("xa"), regex("x*")?.find_all("xa"))
    print(regex("^a")?.find_all("aaa"), regex("é+")?.find_all("café éé"))
    match regex("("):
        case Err(_):
            print("bad pattern")
        case Ok(_):
            print("compiled?")
    var g = gz_open("t.txt.gz", "w")?
    g.write("line one\nline two\n")?
    g.close()
    var h = gz_open("t.txt.gz", "r")?
    print(h.read_line()?, h.lines()?, h.read_line()?)
    var b = gz_open("t.vcf.gz", "bgzf")?
    for i in range(20000):
        b.write(f"chr1\t{i}\tACGT\n")?
    b.close()
    var c = gz_open("t.vcf.gz", "r")?
    lines = c.lines()?
    print(len(lines), lines[0], lines[19999])
    var s = gz_open("t.vcf.gz", "r")?
    var a = s.skip_line()
    var first = s.line_text()
    var b0 = s.line_byte(0)
    var bl = s.line_byte(-1)
    var nn = 0
    while s.skip_line() >= 0:
        nn += 1
    print(a, first, b0, bl, nn, s.skip_line(), s.line_text() == "")
    var q = gz_open("t.csv", "r")?
    var l0 = q.next()
    print(l0, q.line_byte(1), q.line_text(), q.skip_line(), q.line_text(), q.line_slice(3, 6), q.line_slice(0, 0) == "")
    var p = gz_open("t.csv", "r")?
    print(p.read()?)
    print(gz_open("no/such/dir/x.gz", "w").is_err())
    print(csv_split("a;b", '"'))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let run = |mode: &str| -> (String, Vec<Vec<u8>>) {
        for f in ["t.csv", "t.txt.gz", "t.vcf.gz"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let out = match mode {
            "interp" | "jit" => {
                let args: &[&str] = if mode == "interp" { &["run", "--interp", "t.pat"] } else { &["run", "t.pat"] };
                let (_, out, err) = pat(&dir, args);
                out + &err
            }
            _ => {
                let mut args = vec!["t.pat", "-o", "tbin"];
                if mode == "llvm" {
                    args.push("--release");
                }
                let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
                assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
                let r = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
                String::from_utf8_lossy(&r.stdout).to_string() + &String::from_utf8_lossy(&r.stderr)
            }
        };
        let files = ["t.csv", "t.txt.gz", "t.vcf.gz"].iter().map(|f| std::fs::read(dir.join(f)).unwrap_or_default()).collect();
        (out, files)
    };
    let (want, want_files) = run("interp");
    for line in [
        "[a, b,c, say \"hi\", ] [x, y, , z] []",
        "3 true [1, Ada, Countess]",
        "7:GG \\ and 9:TT \\ -a-b-c- --a-",
        "[a, b, c] [, , a, ] [x, , ]",
        "[a] [é, éé]",
        "Some([b, , b])",
        "bad pattern",
        "line one [line two] ",
        "20000 chr1\t0\tACGT chr1\t19999\tACGT",
        "11 chr1\t0\tACGT 99 84 19999 -1 true",
        "Some(id,name) 100 id,name 17 1,\"Ada, Countess\" Ada true",
        "true",
        "panic: RuntimeError: a CSV separator is one ASCII character other than a quote or a line break",
    ] {
        assert!(want.contains(line), "missing {:?} in\n{}", line, want);
    }
    // the BGZF file ends with the standard end-of-file block
    let eof = [31u8, 139, 8, 4, 0, 0, 0, 0, 0, 255, 6, 0, 66, 67, 2, 0, 27, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(want_files[2].ends_with(&eof));
    for mode in ["jit", "clif", "llvm"] {
        let (out, files) = run(mode);
        assert_eq!(out, want, "{}", mode);
        assert_eq!(files, want_files, "{}: the files written", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The fault channel (spec/types.md, "What `try` catches"): a closed
/// file's read or write, a GzFile used in the wrong mode, `unwrap()` /
/// `expect()` on an Err or a None panic with a RuntimeError — the same
/// in the interpreter, the JIT and both compiled backends; an Err's
/// panic carries the error's report.
#[test]
fn fault_channel_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_faults_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""Fault cases."""

from std.args import argv
from std.gzip import gz_open


class ParseError:
    """A parse failure.

    msg: what failed.
    """
    msg: str

    @trait(Error)
    def message(self) -> str:
        """The message.

        returns: the text.
        """
        return self.msg


def main() throws IoError:
    """Run the case of the first argument.

    throws IoError: a file could not be opened.
    """
    which = argv()[0]
    var w = open("t.txt", "w")?
    w.write("one\ntwo\n")?
    w.close()
    var f = open("t.txt", "r")?
    print(f.read_line()?)
    var p: Result[int, ParseError] = Err(ParseError("not a number"))
    var v: Result[int, ValueError] = Err(ValueError("negative"))
    var nothing: Option[int] = None
    if which == "read":
        f.close()
        print(f.read_line()?)
    elif which == "lines":
        f.close()
        for line in f:
            print(line)
    elif which == "write":
        w.write("three\n")?
    elif which == "gzread":
        var g = gz_open("t.gz", "w")?
        print(g.read_line()?)
    elif which == "gzwrite":
        var g = gz_open("t.gz", "w")?
        g.close()
        var h = gz_open("t.gz", "r")?
        h.write("x")?
    elif which == "unwrap":
        print(p.unwrap())
    elif which == "expect":
        print(v.expect("the count"))
    elif which == "none":
        print(nothing.unwrap())
    elif which == "expectnone":
        print(nothing.expect("a value"))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tclif"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tllvm", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    for (case, want) in [
        ("read", "panic: RuntimeError: file is closed"),
        ("lines", "panic: RuntimeError: file is closed"),
        ("write", "panic: RuntimeError: file is closed"),
        ("gzread", "panic: RuntimeError: the file is not open for reading"),
        ("gzwrite", "panic: RuntimeError: the file is not open for writing"),
        ("unwrap", "panic: RuntimeError: called unwrap() on Err: ParseError: not a number"),
        ("expect", "panic: RuntimeError: the count: ValueError: negative"),
        ("none", "panic: RuntimeError: called unwrap() on None"),
        ("expectnone", "panic: RuntimeError: a value"),
    ] {
        let (ok, out, err) = pat(&dir, &["run", "--interp", "t.pat", case]);
        assert!(!ok && err.trim() == want, "interp {}: {}{}", case, out, err);
        assert_eq!(out, "one\n", "interp {}", case);
        let (_, jout, jerr) = pat(&dir, &["run", "t.pat", case]);
        assert_eq!((jout.as_str(), jerr.trim()), (out.as_str(), want), "jit {}", case);
        for bin in ["tclif", "tllvm"] {
            let r = Command::new(dir.join(bin)).arg(case).current_dir(&dir).output().unwrap();
            assert!(!r.status.success(), "{} {}", bin, case);
            assert_eq!(String::from_utf8_lossy(&r.stdout), out, "{} {}", bin, case);
            assert_eq!(String::from_utf8_lossy(&r.stderr).trim(), want, "{} {}", bin, case);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A closed socket's read, write or accept panics with a RuntimeError
/// (a fault, as a closed file's read) — the same in the interpreter, the
/// JIT and both compiled backends.
#[test]
fn closed_socket_is_a_fault_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_sockets_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""Closed socket cases."""

from std.args import argv
from std.net import connect, listen


async def run(which: str) -> str throws IoError:
    """Use a closed socket.

    which: the case.
    returns: what was read.
    throws IoError: a socket operation failed.
    """
    var l = listen("127.0.0.1", 0)?
    var c = await connect("127.0.0.1", l.port())
    var s = await l.accept()
    print("connected")
    if which == "read":
        c.close()
        return await c.read(10)
    elif which == "write":
        s.close()
        await s.write("x")
    elif which == "accept":
        l.close()
        var t = await l.accept()
    return ""


def main() throws IoError:
    """Run the case of the first argument.

    throws IoError: a socket operation failed.
    """
    print(block_on(run(argv()[0])))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tclif"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tllvm", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    for (case, want) in [
        ("read", "panic: RuntimeError: read: the connection is closed"),
        ("write", "panic: RuntimeError: write: the connection is closed"),
        ("accept", "panic: RuntimeError: accept: the listener is closed"),
    ] {
        let (ok, out, err) = pat(&dir, &["run", "--interp", "t.pat", case]);
        assert!(!ok && err.trim() == want, "interp {}: {}{}", case, out, err);
        assert_eq!(out, "connected\n", "interp {}", case);
        let (_, jout, jerr) = pat(&dir, &["run", "t.pat", case]);
        assert_eq!((jout.as_str(), jerr.trim()), (out.as_str(), want), "jit {}", case);
        for bin in ["tclif", "tllvm"] {
            let r = Command::new(dir.join(bin)).arg(case).current_dir(&dir).output().unwrap();
            assert!(!r.status.success(), "{} {}", bin, case);
            assert_eq!(String::from_utf8_lossy(&r.stdout), out, "{} {}", bin, case);
            assert_eq!(String::from_utf8_lossy(&r.stderr).trim(), want, "{} {}", bin, case);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// ndarray: the same results and the same panics in the interpreter,
/// the JIT and both compiled backends — shapes that differ, an index out
/// of bounds, an overflow at the element type's width, an empty
/// reduction, ragged lists, a division by zero, a matmul of mismatched
/// shapes; float16 arithmetic rounds at every element operation.
#[test]
fn ndarray_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_ndarray_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""ndarray cases."""

from std.args import argv


def main():
    """Run the case of the first argument."""
    which = argv()[0]
    var h: ndarray[float16, 1] = ndarray([0.1, 0.2, 0.3, 1000.0])
    var w: ndarray[int8, 1] = ndarray([100, -100])
    print(h * 3.0, h.sum(), (h / 7.0).mean(), w - 27, w.min(), w.argmin(), -w)
    var g: ndarray[int, 2] = ndarray([[1, 2, 3], [4, 5, 6]])
    print(g[1], g[:, 2], g[0:1, 1:], g[-1, -1], g[:, 1:].clone().reshape(4), g.broadcast_to((2, 2, 3)).sum())
    if which == "shapes":
        print(ndarray([1.0, 2.0]) + ndarray([1.0, 2.0, 3.0]))
    elif which == "index":
        print(ndarray([[1, 2], [3, 4]])[2, 0])
    elif which == "overflow":
        print(w + w)
    elif which == "empty":
        var e: ndarray[float, 1] = ndarray(0, 0.0)
        print(e.sum(), e.size(), e)
        print(e.min())
    elif which == "ragged":
        print(ndarray([[1, 2], [3]]))
    elif which == "zero":
        print(ndarray([4, 5]) / ndarray([2, 0]))
    elif which == "matmul":
        a = ndarray((2, 3), 1.0)
        print(matmul(a, a))
    elif which == "broadcast":
        var b = ndarray([1.0, 2.0]).broadcast_to((3, 2))
        print(b)
        b[0, 0] = 5.0
    elif which == "mapped":
        save_npy("m.npy", ndarray([1, 2, 3]))
        var m: ndarray[int, 1] = map_npy("m.npy").unwrap()
        print(m, m.sum())
        m[0] = 9
    elif which == "noncontiguous":
        g = ndarray((4, 4), 1)
        print(g[:, 1:3].reshape(8))
    elif which == "resize":
        print(ndarray(range(6)).reshape((4, 2)))
    elif which == "cannot":
        print(ndarray([1, 2, 3]).broadcast_to((2, 2)))
    elif which == "viewshape":
        var gv = ndarray((3, 3), 0)
        gv[0] = ndarray([1, 2])
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tclif"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tllvm", "--release"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    for (case, want) in [
        ("shapes", "panic: RuntimeError: ndarray shapes (2,) and (3,) differ"),
        ("index", "panic: IndexError: ndarray index out of bounds"),
        ("overflow", "panic: RuntimeError: integer overflow"),
        ("empty", "panic: RuntimeError: min() of an empty ndarray"),
        ("ragged", "panic: RuntimeError: ndarray(xs): the nested lists have unequal lengths"),
        ("zero", "panic: RuntimeError: division by zero"),
        ("matmul", "panic: RuntimeError: matmul of shapes (2, 3) and (2, 3)"),
        ("broadcast", "panic: RuntimeError: this ndarray is read-only (a mapped file, a broadcast view or a Python array)"),
        ("mapped", "panic: RuntimeError: this ndarray is read-only (a mapped file, a broadcast view or a Python array)"),
        ("noncontiguous", "panic: RuntimeError: reshape of a non-contiguous view (clone() it first)"),
        ("resize", "panic: RuntimeError: cannot reshape (6,) to 8 elements"),
        ("cannot", "panic: RuntimeError: cannot broadcast (3,): extent 3 to 2"),
        ("viewshape", "panic: RuntimeError: ndarray shapes (3,) and (2,) differ"),
    ] {
        let (ok, out, err) = pat(&dir, &["run", "--interp", "t.pat", case]);
        assert!(!ok && err.contains(want), "interp {}: {}{}", case, out, err);
        let first = out.lines().next().unwrap_or("").to_string();
        assert_eq!(first, "[0.2998, 0.5996, 0.9004, 3000.0] 1000.5 35.74018096923828 [73, -127] -100 1 [-100, 100]");
        let (_, jout, jerr) = pat(&dir, &["run", "t.pat", case]);
        assert_eq!((jout.as_str(), jerr.trim()), (out.as_str(), err.trim()), "jit {}", case);
        for bin in ["tclif", "tllvm"] {
            let r = Command::new(dir.join(bin)).arg(case).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&r.stdout), out, "{} {}", bin, case);
            assert_eq!(String::from_utf8_lossy(&r.stderr).trim(), err.trim(), "{} {}", bin, case);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `//` is floor division and `%` its remainder (the divisor's sign), on
/// int, an integer kind and floats; `rem` is the truncated remainder;
/// `//=`, `checked_mod` and an `operator //` impl; a zero divisor and
/// `MIN // -1` panic — the same in every mode.
#[test]
fn floor_division_and_modulo_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_floordiv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("d.pat"), FLOORDIV).unwrap();
    let want = "7 2 3 1 1 3 true\n7 -2 -4 -1 1 -3 true\n-7 2 -4 1 -1 -3 true\n-7 -2 3 -1 -1 3 true\n\
                -6 4 -2 2 -2 -1 true\n0 -3 0 0 0 0 true\n\
                -4 1 -1 -3 true\n3 1 1 3\n\
                -4.0 0.5 -0.5 -4.0 3.0 9.0 true\n-4.0 0.5\n\
                -4 3 Some(1) Some(-1) None\nQ(v = 103)\n0 0 -9223372036854775808\n";
    for args in [&["run", "d.pat"][..], &["run", "--interp", "d.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["d.pat", "-o", "dbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("dbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    // the panics: the operands come from a list (no folding)
    let panics = [
        ("xs[0] // xs[1]", "division by zero"),
        ("xs[0] % xs[1]", "division by zero"),
        ("xs[0].rem(xs[1])", "division by zero"),
        ("(xs[2] - 1) // xs[3]", "integer overflow"),
        ("int8(xs[4]) // int8(xs[3])", "integer overflow"),
    ];
    for (i, (expr, msg)) in panics.iter().enumerate() {
        let file = format!("p{}.pat", i);
        let src = format!(
            "\"\"\"P.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs = [7, 0, -9223372036854775807, -1, -128]\n    print({})\n",
            expr
        );
        std::fs::write(dir.join(&file), src).unwrap();
        for args in [&["run", file.as_str()][..], &["run", "--interp", file.as_str()][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", "pbin"]).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("pbin")).output().unwrap();
        assert!(!run.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&run.stderr).contains(msg), "{}: {}", file, String::from_utf8_lossy(&run.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FLOORDIV: &str = r#""""Floor division and modulo."""

class Q:
    """A wrapper.

    v: its value.
    """
    v: int

    @trait(FloorDiv)
    operator //(self, o: Q) -> Q:
        """Floor-divide, offset.

        o: the divisor.
        returns: the quotient plus 100.
        """
        return Q(self.v // o.v + 100)

def main():
    """Run."""
    var pairs = [(7, 2), (7, -2), (-7, 2), (-7, -2), (-6, 4), (0, -3)]
    for p in pairs:
        var a = p[0]
        var b = p[1]
        print(a, b, a // b, a % b, a.rem(b), a / b, (a // b) * b + a % b == a)
    var s = int8(-7)
    var t = int8(2)
    print(s // t, s % t, s.rem(t), s / t, (s // t) * t + s % t == s)
    var u = uint8(7)
    print(u // uint8(2), u % uint8(2), u.rem(uint8(2)), u / uint8(2))
    var x = -7.5
    print(x // 2.0, x % 2.0, -x % -2.0, -x // -2.0, -x // 2.0, 1.0 // 0.1, (x // 2.0) * 2.0 + x % 2.0 == x)
    var f = float32(-7.5)
    print(f // float32(2.0), f % float32(2.0))
    var n = -17
    n //= 5
    var m = -17
    m %= 5
    print(n, m, (-7).checked_mod(2), 7.checked_mod(-2), 7.checked_mod(0))
    print(Q(7) // Q(2))
    var lo = -9223372036854775807 - 1
    print(lo % -1, lo.rem(-1), lo // 1)
"#;

#[test]
fn fstring_expressions_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fstring_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.pat"), FSTRINGS).unwrap();
    let want = "x\n1 and 2\na, b, c\n42\n   1|\n3.14       42 {lit} 42   |\nq it's\n43 83 true\n[b, c]\nmulti 43 line\n44\na\nb\nc\n1\n5\n1 (1, 2) (1, 2) a \\d(1, 2) [2, 4]\n";
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("fbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    // patfmt keeps the fields' code (a field spanning lines on one line);
    // its output means the same and formats to itself
    let st = Command::new(env!("CARGO_BIN_EXE_patfmt")).arg("f.pat").current_dir(&dir).output().unwrap();
    let formatted = String::from_utf8_lossy(&st.stdout).to_string();
    assert!(formatted.contains(r#"print(f"{d["key"]} and {d[":"]}")"#), "{}", formatted);
    assert!(formatted.contains(r#"print(f"multi {n + 1} line")"#), "{}", formatted);
    std::fs::write(dir.join("g.pat"), &formatted).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patfmt")).arg("g.pat").current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&st.stdout), formatted);
    let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "--interp", "g.pat"]).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&st.stdout), want);
    let rejected = [
        ("u.pat", "    print(f\"{n\")\n    print(2)\n", "u.pat:7:13: error: unterminated `{` in an f-string: expected `}`"),
        ("s.pat", "    print(f\"a {n:>8\")\n", "s.pat:7:15: error: unterminated `{` in an f-string: expected `}`"),
        ("e.pat", "    print(f\"a {n + } b\")\n", "bad f-string interpolation: expected an expression"),
    ];
    for (file, body, msg) in rejected {
        std::fs::write(dir.join(file), format!("\"\"\"R.\"\"\"\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var n = 1\n{}", body)).unwrap();
        for args in [&["run", file][..], &["run", "--interp", file][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", "rbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FSTRINGS: &str = r#""""F-string replacement fields are ordinary code (Python 3.12)."""


def main():
    """Run."""
    var d = {"key": 1, ":": 2}
    var xs = ["a", "b", "c"]
    var x = 3.14159
    var n = 42
    var t = (1, 2)
    print(f"{"x"}")
    print(f"{d["key"]} and {d[":"]}")
    print(f"{", ".join(xs)}")
    print(f"{f"{n}"}")
    print(f"{f"{d["key"]:>4}"}|")
    print(f"{x:.2f} {n:>8} {{lit}} {n:<5}|")
    print(f"{'q'} {"it's"}")
    print(f"{n + 1} {n * 2 - 1} {n < 50}")
    print(f"{xs[1:3]}")
    print(f"""multi {
        n
        + 1
    } line""")
    print(f"{(n +
        2)}")
    print(f"{"\n".join(xs)}")
    print(f'{d['key']}')
    print(f"{ {"k": 5}["k"] }")
    print(f"{(lambda: 1)()} {1, 2} {t} {"a" if true else "b"} {rf"\d{t}"} {[y * 2 for y in [1, 2]]}")
"#;

/// `//`, f-string fields and widening together, in every mode: `//` and
/// `%` of an int and a float, `//` in an f-string field beside a
/// same-quote string, a try-expression widened to float (its temporary
/// converted), and an integer `//` widened is a compile error.
#[test]
fn floor_division_fstrings_and_widening_together() {
    let dir = std::env::temp_dir().join(format!("pat_cli_together_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.pat"), TOGETHER).unwrap();
    let want = "3.0 -4.0 2.0 3.0 3 q\n3.0 1.0 [7.0, 1.5] 7.0\n4.0\n";
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", "mbin"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("mbin")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    std::fs::write(dir.join("e.pat"), "\"\"\"E.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = 7\n    var f: float = a // 2\n    print(f)\n").unwrap();
    let (ok, _, err) = pat(&dir, &["run", "e.pat"]);
    assert!(!ok && err.contains("integer `//` is an integer quotient: write `float(a) // b`"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

const TOGETHER: &str = r#""""M."""

def g(k: int) -> int throws ValueError:
    """G.

    k: k.
    returns: k.
    throws ValueError: neg.
    """
    if k < 0:
        raise ValueError("neg")
    return k

def main():
    """Run."""
    var n = 7
    print(n // 2.0, -n // 2.0, n % 2.5, 7.5 // 2, f"{n // 2} {"q"}")
    var f: float = try g(3) except 0
    var h: float = try g(-3) except 1
    print(f, h, [n, 1.5], max(n, 2.5))
    print(try g(4) except 0.5)
"#;

/// Tuple assignment in every mode: a swap, a Fibonacci step, nested
/// targets, a call's tuple, fields of `var self` and of a `var` object,
/// list elements, owned values handed over (`x, y = y, x` then `move y`);
/// assigning an immutable binding, a type mismatch and a wrong count are
/// compile errors.
#[test]
fn tuple_assignment_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_tuple_assign_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), TUPLE_ASSIGN).unwrap();
    let want = "55 89\ny x\n1 2 3\np [1, 2]\n4 3\n[2, 3] [1]\n[30, 20, 10]\n[[2], [1]]\n[f] [e]\n0 9\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let rejected = [
        ("i.pat", "    a = 1\n    var b = 2\n    a, b = b, a\n", "cannot assign to immutable binding `a`"),
        ("m.pat", "    var a = 1\n    var b = 2\n    a, b = \"x\", a\n", "type mismatch: expected int, found str"),
        ("n.pat", "    var a = 1\n    var b = 2\n    a, b = 1, 2, 3\n", "cannot assign 3 values to 2 targets"),
        ("l.pat", "    xs = [1, 2]\n    a, b = xs\n", "cannot assign list[int] to 2 targets"),
    ];
    for (file, body, msg) in rejected {
        std::fs::write(dir.join(file), format!("\"\"\"R.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n{}", body)).unwrap();
        for args in [&["run", file][..], &["run", "--interp", file][..]] {
            let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            assert!(!st.status.success(), "{:?}", args);
            assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", "rbin"]).current_dir(&dir).output().unwrap();
        assert!(!st.status.success(), "{}", file);
        assert!(String::from_utf8_lossy(&st.stderr).contains(msg), "{}: {}", file, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const TUPLE_ASSIGN: &str = r#""""Tuple assignment."""

class Point:
    """A point.

    x: the abscissa.
    y: the ordinate.
    """
    x: int
    y: int

    def flip(var self):
        """Swap the coordinates."""
        self.x, self.y = self.y, self.x

class Pair:
    """Two lists.

    a: the first.
    b: the second.
    """
    a: list[int]
    b: list[int]

class Box:
    """A box.

    items: its items.
    """
    items: list[str]

def pair() -> tuple[str, list[int]]:
    """A pair.

    returns: a name and its values.
    """
    return ("p", [1, 2])

def main():
    """Run."""
    var a = 0
    var b = 1
    for i in range(10):
        a, b = b, a + b
    print(a, b)
    var s = "x"
    var t = "y"
    s, t = t, s
    print(s, t)
    var c = 0
    (a, (b, c)) = (1, (2, 3))
    print(a, b, c)
    n, vs = pair()
    print(n, vs)
    var q = Point(3, 4)
    q.flip()
    print(q.x, q.y)
    var p = Pair([1], [2, 3])
    p.a, p.b = p.b, p.a
    print(p.a, p.b)
    var xs = [10, 20, 30]
    xs[0], xs[2] = xs[2], xs[0]
    print(xs)
    var ls = [[1], [2]]
    ls[0], ls[1] = ls[1], ls[0]
    print(ls)
    var e = Box(["e"])
    var f = Box(["f"])
    e, f = f, e
    g = move f
    print(e.items, g.items)
    var lo, hi = 9, 0
    lo, hi = hi, lo
    print(lo, hi)
"#;

#[test]
fn list_insert_str_repeat_fs_dirs_json_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_insert_json_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), INSERT_JSON).unwrap();
    link(".", &dir.join("lnk"));
    // (a file has no permission bits on Windows yet)
    let want = match cfg!(windows) {
        true => INSERT_JSON_OUT.replace("true true true\ntrue Ok(489)", "true false true\nfalse Err(IoError(\"stat d/h.txt: reading or setting a file's permission bits is not supported on Windows yet\"))"),
        false => INSERT_JSON_OUT.to_string(),
    };
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let _ = std::fs::remove_dir_all(dir.join("d"));
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let _ = std::fs::remove_dir_all(dir.join("d"));
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const INSERT_JSON: &str = r#""""list.insert and pop(i), str * int, the std.fs directory functions,
read_head, realpath, getcwd, file_mode, chmod, write_bytes, is_link, stat and lstat,
std.json."""

from std.json import Json, json_loads, json_dumps


def lists():
    """insert clamps as Python; pop(i) is None out of range."""
    var xs = [1, 2, 3]
    xs.insert(1, 9)
    xs.insert(-1, 8)
    xs.insert(100, 7)
    xs.insert(-100, 0)
    print(xs)
    var a = xs.pop(1)
    var b = xs.pop(-1)
    var c = xs.pop(10)
    print(a, b, c, xs)
    var ss = ["a", "b"]
    ss.insert(0, "z")
    ss.insert(2, "y")
    print(ss)
    var z = ss.pop(0)
    print(z, ss)


def strings():
    """A string repeated, every target of `*=`."""
    var s = "ab"
    s *= 2
    var xs = ["q"]
    xs[0] *= 3
    print("é-" * 2, 3 * "x", "[" + "-" * -1 + "]", s, xs, len("é" * 4))


def files():
    """Directories, renames and metadata."""
    print(makedirs("d/x/y").is_ok(), makedirs("d/x/y").is_ok(), mkdir("d/x").is_err(), mkdir("d/z").is_ok())
    write_file("d/f.txt", "hello").unwrap()
    print(file_size("d/f.txt"), is_file("d/f.txt"), is_dir("d/f.txt"), is_dir("d/x"), mtime("d/f.txt").unwrap() > 1.7e9)
    print(rename("d/f.txt", "d/g.txt").is_ok(), exists("d/f.txt"), rename("d/no", "d/q").is_err(), file_size("d/no").is_err())
    print(list_dir("d"), list_dir("d/no").is_err())
    write_file("d/h.txt", "a\x00bc").unwrap()
    print(read_head("d/h.txt", 2), read_head("d/h.txt", 9).unwrap().len(), read_head("d/no", 1).is_err())
    print(realpath("d/x/..").unwrap() == realpath("d").unwrap(), realpath("d").unwrap() == getcwd() + "/d", realpath("d/no").is_err())
    print(chmod("d/h.txt", 0o751).is_ok(), file_mode("d/h.txt"), chmod("d/no", 0o600).is_err(), file_mode("d/no").is_err())
    var raw: list[uint8] = [0, 255, 10, 128]
    print(write_bytes("d/raw.bin", raw).is_ok(), read_bytes("d/raw.bin"), write_bytes("d/no/x", raw).is_err())
    print(is_link("lnk"), is_dir("lnk"), is_link("d/x"), is_link("d/none"))
    var s = stat("d/raw.bin").unwrap()
    var l = lstat("lnk").unwrap()
    print(s[0], s[1], s[2] > 1700000000000000000, l[0], stat("lnk").unwrap()[0], stat("d").unwrap()[0], stat("d/none").is_err(), lstat("d/none").is_err())


def to_json() throws ValueError:
    """Python's text, both ways.

    throws ValueError: never (the bad texts are caught).
    """
    var v = json_loads("{\"b\": [1, 2.5, -0, 1e3, true, null, \"x\\ty\\u00e9\\ud83d\\ude00\"], \"a\": {}, \"d\": \"é\"}")
    print(json_dumps(v))
    print(json_dumps(v, indent = 1, sort_keys = true))
    print(json_dumps(v, ensure_ascii = false))
    print(v.get("b").unwrap().at(1).unwrap().as_float(), v.get("zz").is_none(), v.get("d").unwrap().as_str())
    var o: dict[str, Json] = {}
    o["n"] = JsonInt(3)
    o["s"] = JsonStr("q\"\\")
    print(json_dumps(JsonObject(o)))
    for bad in ["", "[1,]", "{\"a\" 1}", "\"abc", "{1: 2}", "[1]x", "\n  tru"]:
        try:
            var r = json_loads(bad)
            print("accepted", json_dumps(r))
        except ValueError as e:
            print(str(e))


def main() throws ValueError:
    """Each part.

    throws ValueError: from json.
    """
    lists()
    strings()
    files()
    to_json()
"#;

const INSERT_JSON_OUT: &str = r#"[0, 1, 9, 2, 8, 3, 7]
Some(1) Some(7) None [0, 9, 2, 8, 3]
[z, a, y, b]
Some(z) [a, y, b]
é-é- xxx [] abab [qqq] 4
true true true true
Ok(5) true false true true
true false true true
Ok([g.txt, x, z]) true
Ok([97, 0]) 4 true
true true true
true Ok(489) true true
true Ok([0, 255, 10, 128]) true
true true false false
file 4 true link dir dir true true
{"b": [1, 2.5, 0, 1000.0, true, null, "x\ty\u00e9\ud83d\ude00"], "a": {}, "d": "\u00e9"}
{
 "a": {},
 "b": [
  1,
  2.5,
  0,
  1000.0,
  true,
  null,
  "x\ty\u00e9\ud83d\ude00"
 ],
 "d": "\u00e9"
}
{"b": [1, 2.5, 0, 1000.0, true, null, "x\tyé😀"], "a": {}, "d": "é"}
Some(2.5) true Some(é)
{"n": 3, "s": "q\"\\"}
ValueError("Expecting value: line 1 column 1 (char 0)")
ValueError("Illegal trailing comma before end of array: line 1 column 3 (char 2)")
ValueError("Expecting ':' delimiter: line 1 column 6 (char 5)")
ValueError("Unterminated string starting at: line 1 column 1 (char 0)")
ValueError("Expecting property name enclosed in double quotes: line 1 column 2 (char 1)")
ValueError("Extra data: line 1 column 4 (char 3)")
ValueError("Expecting value: line 2 column 3 (char 3)")
"#;

/// std.net over a Unix domain socket, with bytes that are not UTF-8:
/// `listen_unix`, `connect_unix`, `Conn.read_bytes` / `write_bytes`, the
/// same in every mode (an existing path refused, a missing one an
/// IoError worded as TCP's).
#[test]
fn unix_sockets_and_bytes_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_unix_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), UNIX_SOCKETS).unwrap();
    let want = "0 true\n[[0, 255, 104, 200], [0, 255, 104, 200, 0, 255, 104, 200, 33]]\nIoError(\"connect s.sock: No such file or directory (os error 2)\")\n";
    // (Windows says of no file what it says of one that nobody listens at)
    let want = if cfg!(windows) { want.replace("No such file or directory (os error 2)", "No connection could be made because the target machine actively refused it. (os error 10061)") } else { want.to_string() };
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const UNIX_SOCKETS: &str = r#""""Unix sockets and bytes."""

from std.future import gather
from std.net import listen_unix, connect_unix


async def serve(l: Listener) -> list[uint8] throws IoError:
    """Echo one message, its bytes doubled in count.

    l: the listener.
    returns: what it read.
    throws IoError: a socket failed.
    """
    var c = await l.accept()
    var b = await c.read_bytes(100)
    var twice = b.clone()
    twice.extend(b.clone())
    await c.write_bytes(twice)
    await c.write("!")
    c.close()
    return b


async def client(path: str) -> list[uint8] throws IoError:
    """Send bytes, read the answer to its end.

    path: the socket.
    returns: the answer.
    throws IoError: a socket failed.
    """
    var c = await connect_unix(path)
    var msg: list[uint8] = [0, 255, 104, 200]
    await c.write_bytes(msg)
    var out: list[uint8] = []
    while true:
        var r = await c.read_bytes(3)
        if len(r) == 0:
            break
        out.extend(move r)
    return out


async def both(l: Listener) -> list[list[uint8]] throws IoError:
    """Serve and connect at once.

    l: the listener.
    returns: the server's and the client's bytes.
    throws IoError: a socket failed.
    """
    return await gather([serve(l), client("s.sock")])


def main() throws IoError:
    """Run it.

    throws IoError: a socket failed.
    """
    if exists("s.sock"):
        remove("s.sock")?
    var l = listen_unix("s.sock")?
    print(l.port(), listen_unix("s.sock").is_err())
    print(block_on(both(l)))
    l.close()
    remove("s.sock")?
    try:
        block_on(connect_unix("s.sock"))
    except IoError as e:
        print(str(e))
"#;

/// `open(path)` reads, as `open(path, "r")`, in every mode (it passed
/// the checker and then failed in each).
#[test]
fn open_with_one_argument_reads_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_open1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), OPEN_ONE_ARG).unwrap();
    std::fs::write(dir.join("in.txt"), "first\n\nthird\n").unwrap();
    let want = "first\n\nthird\n3\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const OPEN_ONE_ARG: &str = r#""""open(path) reads."""


def main() throws IoError:
    """Read a file through open(path).

    throws IoError: it cannot be read.
    """
    var n = 0
    for line in open("in.txt")?:
        print(line)
        n += 1
    print(n)
"#;

/// The commands that run a program in each mode, from `dir` (compiled
/// there first for patc and patc --release).
fn every_mode_commands(dir: &Path, file: &str) -> Vec<(String, Command)> {
    let mut out = Vec::new();
    for args in [&["run", file][..], &["run", "--interp", file][..]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat"));
        c.args(args).current_dir(dir);
        out.push((args.join(" "), c));
    }
    for rel in [&[][..], &["--release"][..]] {
        let bin = if rel.is_empty() { "tbin" } else { "tbin_rel" };
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file, "-o", bin]).args(rel).current_dir(dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let mut c = Command::new(dir.join(bin));
        c.current_dir(dir);
        out.push((format!("patc {:?}", rel), c));
    }
    out
}

/// std.fs's `remove_tree` (tests/data/fs/remove_tree.pat) in every mode
/// and on wasm: a tree removed with its files, its subdirectories and its
/// links, never what a link points to (a link given is removed itself);
/// a missing path, a file, and a directory it may not write give
/// `remove_tree <path>: <reason> (os error N)`, naming the path that
/// failed.
// (a directory it may not write is one by its permission bits)
#[cfg(unix)]
#[test]
fn remove_tree_in_every_mode() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = std::env::temp_dir().join(format!("pat_cli_remove_tree_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fs/remove_tree.pat"), dir.join("rt.pat")).unwrap();
    let make = |d: &Path| {
        for sub in ["t/a/b", "keep/inner", "ro/sub"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        std::fs::write(d.join("t/a/b/f.txt"), "x").unwrap();
        std::fs::write(d.join("t/g.txt"), "y").unwrap();
        std::fs::write(d.join("keep/inner/k.txt"), "k").unwrap();
        std::fs::write(d.join("ro/sub/f"), "z").unwrap();
        symlink("../keep", d.join("t/link")).unwrap();
        symlink("keep", d.join("toplink")).unwrap();
        std::fs::set_permissions(d.join("ro/sub"), std::fs::Permissions::from_mode(0o555)).unwrap();
    };
    let want = "ok\nfalse true\nok\nfalse true\nIoError(\"remove_tree missing: No such file or directory (os error 2)\")\nIoError(\"remove_tree keep/inner/k.txt: Not a directory (os error 20)\")\nIoError(\"remove_tree ro/sub/f: Permission denied (os error 13)\")\ntrue\nok\nfalse\nok\n[]\n";
    // the program's path absolute: each run's directory is the tree's
    let file = dir.join("rt.pat").to_string_lossy().into_owned();
    let mut runs = every_mode_commands(&dir, &file);
    let wasm_ok = Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success())
        && Command::new(env!("CARGO_BIN_EXE_patc")).args(["rt.pat", "-o", "rt.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap().status.success();
    if wasm_ok {
        let mut c = Command::new("wasmtime");
        c.args(["run", "--dir=."]).arg(dir.join("rt.wasm"));
        runs.push(("wasm".to_string(), c));
    }
    for (mode, mut c) in runs {
        let work = dir.join("work");
        make(&work);
        let out = c.current_dir(&work).output().unwrap();
        let got = String::from_utf8_lossy(&out.stdout);
        if mode == "wasm" {
            // WASI's errno numbers and permissions differ: the removals
            // only
            assert!(got.starts_with("ok\nfalse true\nok\nfalse true\n"), "{}: {}{}", mode, got, String::from_utf8_lossy(&out.stderr));
        } else {
            assert_eq!(got, want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
        }
        let _ = std::fs::remove_dir_all(&work);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.zip (tests/data/zip/read.pat) on archives Python's zipfile writes
/// (tests/data/zip/make.py): stored, deflated, an empty entry, a
/// directory, UTF-8 and code page 437 names, ZIP64 fields and end
/// records, each entry read whole and in chunks; a bad CRC-32, an
/// unsupported method, a truncated archive, a file that is no archive,
/// a missing one. The same output in every mode (and on wasm, but for
/// WASI's errno number), as Python reads the archives. Skipped without
/// python3.
#[test]
fn zip_reader_in_every_mode() {
    if Command::new("python3").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("no python3: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_zip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/zip");
    std::fs::copy(data.join("read.pat"), dir.join("read.pat")).unwrap();
    let made = Command::new("python3").arg("-I").arg(data.join("make.py")).current_dir(&dir).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let want = here(&std::fs::read_to_string(dir.join("expected.txt")).unwrap());
    let mut runs = every_mode_commands(&dir, "read.pat");
    let wasm = Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success())
        && Command::new(env!("CARGO_BIN_EXE_patc")).args(["read.pat", "-o", "read.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap().status.success();
    if wasm {
        let mut c = Command::new("wasmtime");
        c.args(["run", "--dir=.", "read.wasm"]).current_dir(&dir);
        runs.push(("wasm".to_string(), c));
    }
    for (mode, mut c) in runs {
        let out = c.output().unwrap();
        let mut got = String::from_utf8_lossy(&out.stdout).into_owned();
        if mode == "wasm" {
            // WASI's ENOENT
            got = got.replace("(os error 44)", "(os error 2)");
        }
        assert_eq!(got, want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `json_loads` (tests/data/json/loads.pat) on the cases of
/// tests/data/json/cases.txt in every mode and on wasm: escapes and
/// surrogate pairs, ints at the 64-bit bounds and beyond, floats, nesting
/// at the depth limit and past it, and Python's error messages with their
/// positions — the values and the messages of expected.txt.
#[test]
fn json_loads_cases_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_json_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/json");
    for f in ["loads.pat", "cases.txt"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = std::fs::read_to_string(data.join("expected.txt")).unwrap();
    let mut runs = every_mode_commands(&dir, "loads.pat");
    let wasm = Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success())
        && Command::new(env!("CARGO_BIN_EXE_patc")).args(["loads.pat", "-o", "loads.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap().status.success();
    if wasm {
        let mut c = Command::new("wasmtime");
        c.args(["run", "--dir=.", "loads.wasm"]).current_dir(&dir);
        runs.push(("wasm".to_string(), c));
    }
    for (mode, mut c) in runs {
        let out = c.arg("cases.txt").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `flush()`: a line printed to a pipe arrives while the program still
/// runs (it then waits a minute, and is killed once the line is read).
#[test]
fn flush_sends_a_printed_line_through_a_pipe_in_every_mode() {
    use std::io::BufRead;
    use std::process::Stdio;
    let dir = std::env::temp_dir().join(format!("pat_cli_flush_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), FLUSH_THEN_WAIT).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        // the line came while the program waits, not at its exit
        let running = child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        let _ = child.wait();
        assert_eq!(line, "ready\n", "{}", mode);
        assert!(running, "{}: the line came only when the program ended", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const FLUSH_THEN_WAIT: &str = r#""""Print, flush, then wait."""

from std.future import block_on, sleep


def main():
    """Announce readiness, then wait a minute."""
    print("ready")
    flush()
    block_on(sleep(60.0))
"#;

/// `for line in stdin()`: each line as it comes through a pipe (the
/// answer read before the next line is written), empty lines kept, the
/// loop ended by the end of input; `read_line` before and after reads
/// the same buffer.
#[test]
fn stdin_loop_sees_empty_lines_and_ends_in_every_mode() {
    use std::io::{BufRead, Write};
    use std::process::Stdio;
    let dir = std::env::temp_dir().join(format!("pat_cli_stdin_loop_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), STDIN_LOOP).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut got = Vec::new();
        let next = |out: &mut std::io::BufReader<std::process::ChildStdout>| {
            let mut l = String::new();
            out.read_line(&mut l).unwrap();
            l
        };
        input.write_all(b"head\na\n").unwrap();
        input.flush().unwrap();
        got.push(next(&mut out));
        got.push(next(&mut out));
        // an empty line, answered before the input ends
        input.write_all(b"\n").unwrap();
        input.flush().unwrap();
        got.push(next(&mut out));
        input.write_all(b"b\nlast").unwrap();
        drop(input);
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
        let st = child.wait().unwrap();
        assert!(st.success(), "{}", mode);
        assert_eq!(got.concat() + &rest, "<head>\n[a]\n[]\n[b]\n[last]\n4\n<>\n", "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const STDIN_LOOP: &str = r#""""Read standard input to its end."""


def main() throws IoError:
    """Echo a first line, each line of the rest as it comes (empty ones
    too), their count, and what read_line gives at the end.

    throws IoError: standard input cannot be read.
    """
    print(f"<{read_line()?}>")
    flush()
    var n = 0
    for line in stdin():
        print(f"[{line}]")
        flush()
        n += 1
    print(n)
    print(f"<{read_line()?}>")
"#;

/// std.process's `getuid()` and `Conn.peer_uid()`: a Unix domain
/// socket's peer is this process's user, on both ends; a TCP connection
/// has no peer uid (an IoError that says so); the same in every mode.
/// The wasm target refuses both at compile time.
#[test]
#[cfg_attr(windows, ignore = "a user has no number on Windows")]
fn peer_uid_and_getuid_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_peer_uid_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), PEER_UID).unwrap();
    let want = "true\n[same user: true, client side: true]\n[IoError(\"peer_uid: not a Unix domain socket\"), tcp]\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let st = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        assert!(!st.status.success());
        assert!(err.contains("does not support std.process's `getuid`, std.net"), "{}", err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const PEER_UID: &str = r#""""Who is connected."""

from std.future import gather
from std.net import listen, listen_unix, connect, connect_unix
from std.process import getuid


async def serve(l: Listener) -> str throws IoError:
    """Accept one connection, tell its peer's uid.

    l: the listener.
    returns: whether the peer is this process's user.
    throws IoError: a socket failed.
    """
    var c = await l.accept()
    match c.peer_uid():
        case Ok(u):
            return f"same user: {u == getuid()}"
        case Err(e):
            return str(e)


async def client(path: str) -> str throws IoError:
    """Connect.

    path: the socket.
    returns: what the client's own side says.
    throws IoError: a socket failed.
    """
    var c = await connect_unix(path)
    return f"client side: {c.peer_uid().unwrap() == getuid()}"


async def tcp_client(port: int) -> str throws IoError:
    """Connect over TCP.

    port: the port.
    returns: done.
    throws IoError: a socket failed.
    """
    var c = await connect("127.0.0.1", port)
    return "tcp"


def main() throws IoError:
    """Run it.

    throws IoError: a socket failed.
    """
    print(getuid() >= 0)
    if exists("p.sock"):
        remove("p.sock")?
    var l = listen_unix("p.sock")?
    print(block_on(gather([serve(l), client("p.sock")])))
    remove("p.sock")?
    var t = listen("127.0.0.1", 0)?
    print(block_on(gather([serve(t), tcp_client(t.port())])))
"#;

/// `listen_unix(path, mode)`: the socket has its mode from its creation
/// (bound in a private directory beside the path, which is gone after),
/// an existing path is refused as by `listen_unix(path)`, the process's
/// umask is left alone, `listen_unix(path)` is unchanged; every mode.
#[test]
#[cfg_attr(windows, ignore = "a socket's file has no permission bits on Windows")]
fn listen_unix_with_a_mode_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_unix_mode_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), UNIX_MODE).unwrap();
    let want = "true\n600 [m.sock]\n[hi, ok]\ntrue\ntrue\n[m.sock]\n640\ntrue\ntrue\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let _ = std::fs::remove_dir_all(dir.join("d"));
        let st = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const UNIX_MODE: &str = r#""""A Unix socket's mode from its creation."""

from std.future import gather
from std.net import listen_unix, connect_unix


async def serve(l: Listener) -> str throws IoError:
    """Answer one connection.

    l: the listener.
    returns: what it read.
    throws IoError: a socket failed.
    """
    var c = await l.accept()
    var s = await c.read(10)
    await c.write("ok")
    return s


async def client(path: str) -> str throws IoError:
    """Send, read the answer.

    path: the socket.
    returns: the answer.
    throws IoError: a socket failed.
    """
    var c = await connect_unix(path)
    await c.write("hi")
    return await c.read(10)


def main() throws IoError:
    """Run it.

    throws IoError: a socket failed.
    """
    makedirs("d")?
    write_file("before.txt", "")?
    var l = listen_unix("d/m.sock", 0o600)?
    # the process's umask is left alone
    write_file("after.txt", "")?
    print(file_mode("before.txt")? == file_mode("after.txt")?)
    print(format(file_mode("d/m.sock")?, "o"), list_dir("d")?)
    print(block_on(gather([serve(l), client("d/m.sock")])))
    print(listen_unix("d/m.sock", 0o600).is_err())
    match listen_unix("d/m.sock", 0o660):
        case Err(e):
            print("Address already in use" in str(e))
        case Ok(_):
            print("listened twice")
    print(list_dir("d")?)
    remove("d/m.sock")?
    var l2 = listen_unix("m2.sock", 0o640)?
    print(format(file_mode("m2.sock")?, "o"))
    remove("m2.sock")?
    var l3 = listen_unix("m3.sock")?
    print(exists("m3.sock"))
    remove("m3.sock")?
    print(listen_unix("nodir/x.sock", 0o600).is_err())
"#;

/// std.future's `Event`: a long poll on a Unix socket server waits for
/// another connection's request to set it, on one event loop, without
/// polling; the same in every mode. An Event is not Send: spawned work
/// that would set it from another thread is a compile error.
#[test]
fn event_wakes_a_long_poll_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_event_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // (a socket's file has no permission bits on Windows)
    let src = if cfg!(windows) { EVENT_LONG_POLL.replace(", 0o600", "") } else { EVENT_LONG_POLL.to_string() };
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let want = "[served, woken, posted]\ntrue\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let st = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
    }
    std::fs::write(dir.join("s.pat"), EVENT_SPAWNED).unwrap();
    for args in [&["run", "s.pat"][..], &["run", "--interp", "s.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert!(!st.status.success());
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(err.contains("`e` is not Send (Event)"), "{:?}: {}", args, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const EVENT_LONG_POLL: &str = r#""""A long poll woken by another connection's request, on one loop."""

from std.future import Event, block_on, gather, sleep
from std.net import listen_unix, connect_unix


async def handle(c: Conn, ready: Event) -> none throws IoError:
    """One request: `wait` answers once a post came (a long poll, without
    polling); `post` wakes it.

    c: the connection.
    ready: set by a post.
    throws IoError: a socket failed.
    """
    var req = await c.read(100)
    if req == "wait":
        await ready.wait()
        await c.write("woken")
    else:
        ready.set()
        await c.write("posted")
    c.close()


async def serve(l: Listener, ready: Event, n: int) -> str throws IoError:
    """Serve n connections, each beside the others.

    l: the listener.
    ready: the event.
    n: how many.
    returns: done.
    throws IoError: a socket failed.
    """
    var handles: list[Future[none]] = []
    for i in range(n):
        var c = await l.accept()
        handles.append(spawn_local(handle(c, ready)))
    for h in handles:
        await h
    return "served"


async def ask(path: str, req: str, delay: float) -> str throws IoError:
    """One request after a delay.

    path: the socket.
    req: the request.
    delay: seconds to wait first.
    returns: the answer.
    throws IoError: a socket failed.
    """
    await sleep(delay)
    var c = await connect_unix(path)
    await c.write(req)
    return await c.read(100)


def main() throws IoError:
    """A waiting client, then a posting one.

    throws IoError: a socket failed.
    """
    if exists("lp.sock"):
        remove("lp.sock")?
    var l = listen_unix("lp.sock", 0o600)?
    var ready = Event()
    print(block_on(gather([serve(l, ready, 2), ask("lp.sock", "wait", 0.0), ask("lp.sock", "post", 0.05)])))
    print(ready.is_set())
    remove("lp.sock")?
"#;

const EVENT_SPAWNED: &str = r#""""An Event set from another thread."""

from std.future import Event


def setter(e: Event) -> int:
    """Set it.

    e: the event.
    returns: 1.
    """
    e.set()
    return 1


def main():
    """Run."""
    var e = Event()
    var t = spawn setter(e)
    print(t.join())
"#;

#[test]
fn string_literals_hold_nul_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_nul_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), NUL_LITERALS).unwrap();
    let want = "1 3 3 1\n3 true\n";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const NUL_LITERALS: &str = r#""""A literal's NUL is a character of it."""


def main():
    """Lengths and a split on NUL."""
    print("\x00".byte_len(), "a\x00b".byte_len(), len("a\x00b"), "\u0000".byte_len())
    print(len("a\x00b\x00c".split("\x00")), "a\x00b" == "a" + str(char(0)) + "b")
"#;

/// A program's own `__clone` (a runtime library name) keeps the
/// runtime's; trim_start and trim_end; an exception prints its message
/// as it is; a float from 1e16 prints in the exponent form (Python's
/// repr); a JSON integer beyond the int range reads as a float — the
/// same in every mode. std.process (compiled modes): `env` and `poll`.
#[test]
fn own_runtime_names_trim_float_repr_process_env_poll_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_gaps_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), GAPS).unwrap();
    std::fs::write(dir.join("p.pat"), GAPS_PROCESS).unwrap();
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..], &["run", "p.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        let want = if args.contains(&"p.pat") { GAPS_PROCESS_OUT } else { GAPS_OUT };
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    }
    for (src, want) in [("t.pat", GAPS_OUT), ("p.pat", GAPS_PROCESS_OUT)] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([src, "-o", "tbin"]).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", src);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const GAPS: &str = r#""""Runtime names, trims, exceptions, float repr, big JSON ints."""

from std.json import json_loads, json_dumps, JsonNull, JsonInt


class A:
    """A value.

    x: its number.
    """

    x: int


def __clone(a: A) -> A:
    """A's next.

    a: the value.
    returns: the next.
    """
    return A(a.x + 1)


def main() throws ValueError:
    """Run.

    throws ValueError: not JSON.
    """
    var d = {"k": [1, 2]}
    print(__clone(A(1)).x, d.get("k"))
    print("[" + " \t a b \n".trim_start() + "]", "[" + " a b \r\n".trim_end() + "]", "[" + "\x0ca ".trim() + "]")
    print(ValueError("x\\y\"z"))
    try:
        json_loads("\"a\\qb\"")
    except ValueError as e:
        print(e)
    print([1e15, 1e16, -1e16, 12345678901234567.0, 2.0 ** 70, 9999999999999998.0, 1e-05, 123456789012345.6, 1.5e300])
    print(f"{1e17}", str(2e16))
    var v = json_loads("[18446744073709551615, 9223372036854775807, -9223372036854775808]")
    print(json_dumps(v))
    var w = json_loads("{\"a\": [1, {\"b\": null}]}")
    print(json_dumps(w, separators = (",", ":")), json_dumps(w, indent = 0, separators = (";", "=")).replace("\n", "|"))
    match JsonInt(1):
        case JsonNull:
            print("null")
        case JsonInt(i):
            print("int", i)
        case _:
            print("other")
    for t in ["\"\\u12\"", "\"\\ud800\\u12\"", "[" * 600 + "]" * 600, "[" * 512 + "]" * 512]:
        try:
            print(len(json_dumps(json_loads(t))))
        except ValueError as e:
            print(e)
"#;

const GAPS_OUT: &str = "2 Some([1, 2])
[a b \n] [ a b] [\x0ca]
ValueError(\"x\\y\"z\")
ValueError(\"Invalid \\escape: line 1 column 3 (char 2)\")
[1000000000000000.0, 1e+16, -1e+16, 1.2345678901234568e+16, 1.1805916207174113e+21, 9999999999999998.0, 1e-05, 123456789012345.6, 1.5e+300]
1e+17 2e+16
[1.8446744073709552e+19, 9223372036854775807, -9223372036854775808]
{\"a\":[1,{\"b\":null}]} {|\"a\"=[|1;|{|\"b\"=null|}|]|}
int 1
ValueError(\"Invalid \\uXXXX escape: line 1 column 3 (char 2)\")
ValueError(\"Invalid \\uXXXX escape: line 1 column 9 (char 8)\")
ValueError(\"maximum recursion depth exceeded while decoding a JSON array from a unicode string\")
1024
";

const GAPS_PROCESS: &str = r#""""std.process: env and poll."""

from std.process import start_process, run_process, env_var, set_env, unset_env


def main() throws IoError:
    """Run.

    throws IoError: a child failed.
    """
    var r = run_process(["sh", "-c", "echo $PAT_A:$PAT_B; exit 2"], env = {"PAT_A": "a", "PAT_B": "b c"})?
    print(r.status, r.out.trim())
    var p = start_process(["sh", "-c", "sleep 0.2; exit 5"])?
    print(p.poll())
    while p.poll().is_none():
        pass
    print(p.poll(), p.wait(), p.wait())
    var q = start_process(["true"])?
    print(q.wait(), q.poll())
    set_env("PAT_SET", "x y")
    print(env_var("PAT_SET"), run_process(["sh", "-c", "echo $PAT_SET"])?.out.trim())
    unset_env("PAT_SET")
    print(env_var("PAT_SET"))
"#;

const GAPS_PROCESS_OUT: &str = "2 a:b c\nNone\nSome(5) 5 5\n0 Some(0)\nSome(x y) x y\nNone\n";

/// A child starts with SIGPIPE at its default: `yes` ends without a word
/// when `head` has read enough, by every way to start it. The program
/// ignores its own: a write to a child that ended does not end it.
#[test]
#[cfg_attr(windows, ignore = "a signal of POSIX's")]
fn children_start_with_sigpipe_at_its_default() {
    let src = r#""""Children whose reader ends first."""

from std.process import run_process, start_process

def main() throws IoError:
    """Start one by each way.

    throws IoError: a child does not start.
    """
    var cmd = ["sh", "-c", "yes | head -1; kill -l $(sh -c 'kill -PIPE $$; echo alive >&2'; echo $?)"]
    var r = run_process(cmd)?
    print(r.out.replace("\n", " "), [r.err])
    var g = run_process(cmd, timeout = 60.0)?
    print(g.out == r.out, [g.err])
    var p = start_process(cmd)?
    print(p.stdout.read()? == r.out, [p.stderr.read()?], p.wait())
    var q = start_process(["true"])?
    while q.poll().is_none():
        pass
    q.send("x\n")
    print("still here")
"#;
    runs_in_every_mode("sigpipe", src, "y PIPE  []\ntrue []\ntrue [] 0\nstill here\n");
    // the interpreter has no std.pty
    let dir = std::env::temp_dir().join(format!("pat_cli_sigpipe_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pty = r#""""The same on a terminal."""

from std.pty import start_pty

async def main() throws IoError:
    """Start it.

    throws IoError: it does not start.
    """
    var t = start_pty(["sh", "-c", "yes | head -1"])?
    var text = ""
    while true:
        var piece = await t.read(1000)
        if piece == "":
            break
        text += piece
    print(text.replace("\r", ""), t.wait())
"#;
    std::fs::write(dir.join("p.pat"), pty).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "p.pat"]);
    assert!(ok && out == "y\n 0\n", "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `start_process(..., pipes = false)` in every mode
/// (tests/data/process/shared.pat): the child writes where this process
/// does, after what it printed, and reads what it has not read; `send` and
/// each operation of the `Process`'s files but `close` panic.
#[test]
fn a_child_without_pipes_shares_the_streams_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_shared_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process");
    let (mut src, mut want) = (std::fs::read_to_string(data.join("shared.pat")).unwrap(), std::fs::read_to_string(data.join("shared.txt")).unwrap());
    if cfg!(windows) {
        // (no signals there, and a word of its own for a directory)
        src = src.replace("yes | head -1; kill -l $(sh -c 'kill -PIPE $$; echo alive'; echo $?)", "echo y; echo PIPE");
        want = here(&want.replace("start true: No such file or directory (os error 2)", "start true: The directory name is invalid. (os error 267)"));
    }
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let panics = "RuntimeError: the process has no pipes (it was started with pipes = false)";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        // a reader takes the bytes there are: the first line alone, then
        // the child's
        let mut p = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let mut to = p.stdin.take().unwrap();
        let mut from = std::io::BufReader::new(p.stdout.take().unwrap());
        let mut text = String::new();
        std::io::Write::write_all(&mut to, b"first\n").unwrap();
        while !text.contains("[ first ]") && std::io::BufRead::read_line(&mut from, &mut text).unwrap() > 0 {}
        let _ = std::io::Write::write_all(&mut to, b"second\nthird\n");
        drop(to);
        std::io::Read::read_to_string(&mut from, &mut text).unwrap();
        let o = p.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(text, want, "{}: {}", mode, err);
        assert!(!o.status.success() && err.contains(panics) && err.contains("err two\n"), "{}: {}", mode, err);
    }
    for use_ in ["p.stdout.read()", "p.stderr.read_line()", "p.stdin.write(\"x\")", "p.stdout.lines()", "p.stdin.fileno()"] {
        let src = format!("\"\"\"One use.\"\"\"\n\nfrom std.process import start_process\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: no.\n    \"\"\"\n    var p = start_process([\"true\"], pipes = false)?\n    print(p.wait())\n    print({})\n", use_);
        std::fs::write(dir.join("u.pat"), src).unwrap();
        for args in [&["run", "u.pat"][..], &["run", "--interp", "u.pat"]] {
            let (ok, out, err) = pat(&dir, args);
            assert!(!ok && out == "0\n" && err.contains(panics), "{} {:?}: {}{}", use_, args, out, err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tasks that read standard input together, by a loop, `read_line` and
/// `lines()` (tests/data/freestanding_tasks/shared_stdin.pat): each of
/// 200,000 lines goes whole to one of them, after a loop left early and one
/// that panicked; in every mode, on one thread of the pool and on many, and
/// on wasm.
#[test]
fn tasks_read_stdin_together_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_shared_stdin_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/freestanding_tasks/shared_stdin.pat"), dir.join("t.pat")).unwrap();
    let lines: String = (1..=200_000).map(|i| format!("{}\n", i)).collect();
    std::fs::write(dir.join("in.txt"), lines).unwrap();
    let mut runs: Vec<(String, Command)> = Vec::new();
    for threads in ["1", "8", "8", "8"] {
        for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
            if mode.contains("--interp") && threads == "8" {
                continue; // (its tasks run in turn, the same each time)
            }
            c.env("PAT_THREADS", threads);
            runs.push((format!("{}, {} threads", mode, threads), c));
        }
    }
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let mut c = Command::new("wasmtime");
        c.args(["run", "t.wasm"]).current_dir(&dir);
        runs.push(("wasm".into(), c));
    }
    for (mode, mut c) in runs {
        let o = c.stdin(std::fs::File::open(dir.join("in.txt")).unwrap()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), err.as_str()), ("6\n4\n199996 20000099990\n[] true\n", "detached task failed: panic: one line is enough\n"), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two tasks wait for standard input, a pipe with nothing in it yet, on a
/// pool of two threads: a third task runs meanwhile
/// (tests/data/freestanding_tasks/patient.pat).
#[test]
fn tasks_that_wait_for_stdin_leave_the_others_running() {
    use std::io::{BufRead, Read, Write};
    use std::process::Stdio;
    let dir = std::env::temp_dir().join(format!("pat_cli_patient_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/freestanding_tasks/patient.pat"), dir.join("t.pat")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        if mode.contains("--interp") {
            continue; // (a task runs there when the program waits for one)
        }
        let mut p = c.env("PAT_THREADS", "2").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (mut out, mut first, mut rest) = (std::io::BufReader::new(p.stdout.take().unwrap()), String::new(), String::new());
        out.read_line(&mut first).unwrap();
        p.stdin.take().unwrap().write_all(b"1\n2\n3\n4").unwrap();
        out.read_to_string(&mut rest).unwrap();
        assert_eq!((first.as_str(), rest.as_str(), p.wait().unwrap().code()), ("worked 1\n", "10\n", Some(0)), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What this process wrote to a file that is still open is there for a child
/// that starts (tests/data/process/kept.pat): `run_process` and
/// `start_process`, on pipes, with files and without, given their arguments
/// alone or an environment and a time limit too; and a program on a
/// pseudo-terminal, in the modes that have std.pty.
#[test]
fn a_child_reads_what_was_written_before_it_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_kept_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process/kept.pat"), dir.join("t.pat")).unwrap();
    let want = "[one]\n[one two]\n[one two three]\n[one two three four]\n[one two three four five]\n0 [one two three four five six]\none two three four five six seven\n0\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    if cfg!(windows) {
        // (no std.pty yet)
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let pty = "\"\"\"A terminal's program.\"\"\"\n\nfrom std.future import block_on\nfrom std.pty import start_pty\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: no.\n    \"\"\"\n    var f = open(\"pty.txt\", \"w\")?\n    f.write(\"kept\")?\n    var p = start_pty([\"cat\", \"pty.txt\"])?\n    print(block_on(p.read(100)))\n    print(p.wait())\n    f.close()?\n";
    std::fs::write(dir.join("p.pat"), pty).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "p.pat"]);
    assert!(ok && out == "kept\n0\n", "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `File.take` in every mode (tests/data/process/take.pat): a task has one
/// stream of a child and the program the other, a file goes on where it was,
/// read or written, standard input too, and the File left can only be closed.
#[test]
fn a_file_is_taken_out_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_take_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process/take.pat"), dir.join("t.pat")).unwrap();
    std::fs::write(dir.join("in.txt"), "x\ny\n").unwrap();
    let want = "500 0\n500 true 0\na\nstart_process: stdin is a closed file\n[b\nc\n] true\none two\n[x, y]\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.stdin(std::fs::File::open(dir.join("in.txt")).unwrap()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, err);
        assert!(!o.status.success() && err.contains("panic: RuntimeError: file is closed"), "{}: {}", mode, err);
    }
    let left = "\"\"\"Left.\"\"\"\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: no.\n    \"\"\"\n    var f = open(\"in.txt\")?\n    var g = f.take()\n    print(g.read_line()?)\n    flush()\n    f.read_line()?\n";
    std::fs::write(dir.join("left.pat"), left).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "left.pat") {
        let o = c.output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.stdout == b"x\n" && err.contains("panic: RuntimeError: the file was taken (`take`)"), "{}: {}", mode, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `File.read_bytes` and `File.write_bytes` on files, in every mode and on
/// wasm (tests/data/io/file_bytes.pat): every byte as it is, in turn with
/// `read_line`, `next`, `read`, `lines` and `write`, across the buffer's
/// ends, to the end of the file and past it.
#[test]
fn a_files_bytes_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_file_bytes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/io/file_bytes.pat"), dir.join("t.pat")).unwrap();
    let mut runs = every_mode_commands(&dir, "t.pat");
    let wasm_ok = Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success())
        && Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap().status.success();
    if wasm_ok {
        let mut c = Command::new("wasmtime");
        c.args(["run", "--dir=.", "t.wasm"]).current_dir(&dir);
        runs.push(("wasm".to_string(), c));
    }
    let small = "Ok(none) Ok(none)\nOk(none) Ok(none) Ok(none)\nname é [0, 255] [13] [10] Some(a)\n[98] \né []\n\
        [110, 97, 109, 101, 32, 195] [\u{fffd}, \0\u{fffd}, a, b, é] []\n[] [] [] \n";
    for (mode, mut c) in runs {
        let (size, all) = if mode.contains("--interp") {
            ("1", "163789 true\n3609 reads, then 245 bytes\n62 reads, then 245 bytes\n3 reads, then 245 bytes\n7 reads, then 0 bytes\ntrue\n")
        } else {
            ("8", "1309056 true\n29453 reads, then 245 bytes\n475 reads, then 245 bytes\n40 reads, then 245 bytes\n31 reads, then 245 bytes\ntrue\n")
        };
        let o = c.arg(size).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), format!("{}{}", small, all), "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success(), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same on pipes, in every mode (tests/data/process/bytes.pat): a child's
/// streams both ways, the two ends of `pipe()`, and standard input whose
/// bytes come slowly: a call waits until it has them all.
#[test]
fn a_pipes_bytes_in_every_mode() {
    tools();
    use std::io::Write;
    use std::process::Stdio;
    let dir = std::env::temp_dir().join(format!("pat_cli_pipe_bytes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process/bytes.pat"), dir.join("t.pat")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        // (the interpreter's tasks take turns: the pipes hold what the first
        // one writes)
        let times = if mode.contains("--interp") { 15 } else { 100 };
        let mut p = c.arg(times.to_string()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut to = p.stdin.take().unwrap();
        for part in [&b"one\na"[..], b"b\0\xff cd\nx", b"y\nend\xfe"] {
            to.write_all(part).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        drop(to);
        let o = p.wait_with_output().unwrap();
        let want = format!(
            "({}, {}) {} 0\nhead [97, 98, 99, 255, 0] Some(d) [108, 97, 115, 116]\n[254] [33] [] 0\n[1, 10] two [128] []\n\
             one [97, 98, 0, 255]  cd [120] Some(y)\n[101, 110, 100, 254] []\n",
            times * 3004,
            times * 376434,
            times * 376434
        );
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success(), "{}", mode);
    }
    // tasks that read standard input together: each byte goes to one
    let together = "\"\"\"Together.\"\"\"\n\ndef sums(k: int) -> int:\n    \"\"\"Bytes to the end.\n\n    k: how many a call.\n    returns: their sum.\n    \"\"\"\n    var all = 0\n    while true:\n        var b = stdin().read_bytes(k).unwrap()\n        for x in b:\n            all += int(x)\n        if len(b) < k:\n            return all\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var ts = [spawn sums(k) for k in [1, 100, 5000, 70000]]\n    var all = 0\n    for t in move ts:\n        all += t.join()\n    print(all)\n";
    std::fs::write(dir.join("s.pat"), together).unwrap();
    let bytes: Vec<u8> = (0..400_000u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(dir.join("in"), &bytes).unwrap();
    let want = format!("{}\n", bytes.iter().map(|&b| b as u64).sum::<u64>());
    for (mode, mut c) in every_mode_commands(&dir, "s.pat") {
        let o = c.env("PAT_THREADS", "4").stdin(std::fs::File::open(dir.join("in")).unwrap()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A terminal says its end once, at a Ctrl-D: after `read_bytes(n)` gave the
/// bytes before it, the next read, whichever it is, gives the end without
/// asking again, and the one after that reads on. So does a file that grows.
/// In every mode.
#[cfg(unix)]
#[test]
fn a_terminals_end_is_given_once_in_every_mode() {
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::Stdio;
    extern "C" {
        fn posix_openpt(flags: i32) -> i32;
        fn grantpt(fd: i32) -> i32;
        fn unlockpt(fd: i32) -> i32;
        fn ptsname(fd: i32) -> *const std::ffi::c_char;
    }
    const NOCTTY: i32 = if cfg!(target_os = "linux") { 0o400 } else { 0x20000 };
    let dir = std::env::temp_dir().join(format!("pat_cli_terminal_end_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""A terminal's end, and a growing file's."""

def main() throws IoError:
    """Read.

    throws IoError: a read failed.
    """
    for n in [100, 65536]:
        print(len(stdin().read_bytes(n)?), len(stdin().read_bytes(n)?))
    print(len(stdin().read_bytes(100)?), [stdin().read_line()?])
    print(len(stdin().read_bytes(70000)?), [stdin().read()?])
    for n in [100, 65536]:
        write_file("f", "ab")?
        var f = open("f")?
        var g = open("f", "a")?
        var first = len(f.read_bytes(n)?)
        g.write("cde")?
        g.close()?
        print(first, len(f.read_bytes(n)?), len(f.read_bytes(n)?), len(f.read_bytes(n)?))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let (mut keys, screen) = unsafe {
            let m = posix_openpt(2 | NOCTTY);
            assert!(m >= 0 && grantpt(m) == 0 && unlockpt(m) == 0, "{}", std::io::Error::last_os_error());
            let name = std::ffi::CStr::from_ptr(ptsname(m)).to_str().unwrap().to_string();
            (std::fs::File::from_raw_fd(m), std::fs::OpenOptions::new().read(true).write(true).custom_flags(NOCTTY).open(name).unwrap())
        };
        keys.write_all("one two\n\x04".repeat(4).as_bytes()).unwrap();
        let mut p = c.stdin(screen.try_clone().unwrap()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // (a program that asks the terminal once more waits for ever)
        let start = std::time::Instant::now();
        while p.try_wait().unwrap().is_none() {
            if start.elapsed().as_secs() > 60 {
                p.kill().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (mut out, mut err) = (String::new(), String::new());
        p.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        p.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        assert_eq!(out, "8 0\n8 0\n8 []\n8 []\n2 0 3 0\n2 0 3 0\n", "{}: {}", mode, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `start_process` with files as stdin, stdout and stderr, in every mode
/// (tests/data/process/files.pat): what this process and its children write
/// to one file keeps its order, a child reads on where this process stopped,
/// what cannot be given is an IoError before anything starts, and no
/// descriptor is left open. The same with files under the numbers 0 to 2
/// (low_files.pat).
#[test]
fn a_child_is_given_files_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_child_files_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process");
    std::fs::write(dir.join("input"), "one\ntwo\nthree\n").unwrap();
    for (name, panics) in [("files", "RuntimeError: the process has no pipe here (start_process was given a file)"), ("low_files", "")] {
        let file = format!("{}.pat", name);
        std::fs::copy(data.join(&file), dir.join(&file)).unwrap();
        let want = here(&std::fs::read_to_string(data.join(format!("{}.txt", name))).unwrap());
        for (mode, mut c) in every_mode_commands(&dir, &file) {
            let o = c.stdin(std::fs::File::open(dir.join("input")).unwrap()).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr);
            assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{} {}: {}", name, mode, err);
            assert!(o.status.success() == panics.is_empty() && err.contains(panics), "{} {}: {}", name, mode, err);
        }
    }
    // a compressed file is another type: a child would read its bytes as
    // they are
    std::fs::write(dir.join("gz.pat"), "\"\"\"One use.\"\"\"\n\nfrom std.gzip import gz_open\nfrom std.process import start_process\n\nstart_process([\"cat\"], stdin = gz_open(\"a.gz\", \"r\").unwrap())\n").unwrap();
    let (ok, _, err) = pat(&dir, &["run", "gz.pat"]);
    assert!(!ok && err.contains("gz.pat:6:") && err.contains("GzFile"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What this process wrote to a file and could not send before a start is
/// an error of that file, reported once by it (the interpreter sends each
/// write at once).
#[cfg(target_os = "linux")]
#[test]
fn a_childs_file_keeps_its_own_error() {
    let src = concat!(
        "\"\"\"A full disk.\"\"\"\n\nfrom std.process import start_process\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: no.\n    \"\"\"\n",
        "    var full = open(\"/dev/full\", \"w\")?\n    var written = full.write(\"header\")\n",
        "    var p = start_process([\"true\"], stdout = full)?\n    print(p.wait())\n    print(written if written.is_err() else full.write(\"more\"), full.close())\n",
    );
    runs_in_every_mode("child_full", src, "0\nErr(IoError(\"write: No space left on device (os error 28)\")) Ok(none)\n");
}

/// A child's arguments and variables reach it one by one, whatever bytes
/// they hold; a NUL in one, a name that is empty or has an `=`, is an
/// IoError, by std.process in every mode and by std.pty.
#[test]
fn a_childs_arguments_hold_any_byte_in_every_mode() {
    tools();
    let src = r#""""Arguments of any bytes."""

from std.process import run_process, start_process




def main() throws IoError:
    """Run.

    throws IoError: no.
    """
    var odd = ["printf", "[%s]", "a\x1fb", "", "c\nd", "é\x01\x7f", "\x1f", ""]
    var r = run_process(odd)?
    print(r.out == "[a\x1fb][][c\nd][é\x01\x7f][\x1f][]", [r.err])
    var en = run_process(["sh", "-c", "printf '%s|%s|%s' \"$A\" \"$B\" \"$C\""], env = {"A": "1\x1fB=2", "B": "", "C": "x=y"})?
    print(en.out == "1\x1fB=2||x=y", run_process(["printf", "ok"])?.out, run_process([""]))
    for argv in [["a\0b"], ["true", "x", "y\0"], ["true"]]:
        match start_process(argv, cwd = "/\0x" if len(argv) == 1 else ""):
            case Ok(_):
                print("started")
            case Err(e):
                print([e.message()])
    for env in [{"": "x"}, {"A=B": "x"}, {"A\0": "x"}, {"A": "x\0y"}]:
        match run_process(["true"], env = env):
            case Ok(_):
                print("started")
            case Err(e):
                print([e.message()])
"#;
    let refused = "[start_process: the program's name holds a NUL]\n[start_process: argument 2 holds a NUL]\n[start_process: cwd holds a NUL]\n\
        [start_process: bad name for a variable of env: ``]\n[start_process: bad name for a variable of env: `A=B`]\n\
        [start_process: a variable's name in env holds a NUL]\n[start_process: the value of `A` in env holds a NUL]\n";
    let want = here(&format!("true []\ntrue ok Err(IoError(\"start : No such file or directory (os error 2)\"))\n{}", refused));
    runs_in_every_mode("child_args", src, &want);
    if cfg!(windows) {
        return; // (no std.pty yet)
    }
    // the interpreter has no std.pty
    let dir = std::env::temp_dir().join(format!("pat_cli_pty_args_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pty = r#""""The same on a terminal."""

from std.pty import start_pty

async def main() throws IoError:
    """Start two.

    throws IoError: one does not start.
    """
    var t = start_pty(["sh", "-c", "printf '%s,' \"$A\" \"$@\"", "sh", "a\x1fb", "", "c"], env = {"A": "1\x1fB=2"})?
    var text = ""
    while true:
        var piece = await t.read(1000)
        if piece == "":
            break
        text += piece
    print(text == "1\x1fB=2,a\x1fb,,c,", t.wait())
    match start_pty(["true", "\0"]):
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())
"#;
    std::fs::write(dir.join("p.pat"), pty).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "p.pat"]);
    assert!(ok && out == "true 0\nstart_pty: argument 1 holds a NUL\n", "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `spawn_local(fut)` starts a future beside the caller on the running
/// event loop (a server's connections); its handle, awaited, gives the
/// result; a failure nobody awaits is reported on stderr; outside an
/// event loop it runs at once — in every mode.
#[test]
fn spawn_local_starts_futures_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_spawn_local_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), SPAWN_LOCAL).unwrap();
    let want = "started\ndone fast\ndone slow\n4\ndone inline\noutside\n6\n";
    let err = "detached future failed: ValueError: boom";
    for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        assert!(String::from_utf8_lossy(&st.stderr).contains(err), "{:?}", args);
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "tbin"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("tbin")).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), want);
    assert!(String::from_utf8_lossy(&run.stderr).contains(err));
    let _ = std::fs::remove_dir_all(&dir);
}

const SPAWN_LOCAL: &str = r#""""spawn_local."""

from std.future import spawn_local, sleep, block_on


async def worker(name: str, delay: float) -> int:
    """Sleep, print, return.

    name: its name.
    delay: how long.
    returns: the name's length.
    """
    await sleep(delay)
    print("done", name)
    return len(name)


async def failing() -> int throws ValueError:
    """Fail after a while.

    returns: never.
    throws ValueError: always.
    """
    await sleep(0.01)
    raise ValueError("boom")


async def root() -> int throws ValueError:
    """Start three, await one.

    returns: a sum.
    throws ValueError: a start.
    """
    var a = spawn_local(worker("slow", 0.05))
    spawn_local(worker("fast", 0.01)).detach()
    spawn_local(failing()).detach()
    print("started")
    var n = await a
    await sleep(0.02)
    return n


def main() throws ValueError:
    """Run.

    throws ValueError: a start.
    """
    print(block_on(root()))
    var h = spawn_local(worker("inline", 0.0))
    print("outside")
    print(block_on(h))
"#;

/// A library or a Python module from tests/data/library: its sources in a
/// fresh directory, built with `args`.
fn library_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pat_cli_lib_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/library")).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
    }
    dir
}

/// Build `args` in `dir` with patc, link `c` (when given) against the
/// library `lib` and run it: its stdout.
fn library_run(dir: &Path, args: &[&str], c: &str, lib: &str) -> String {
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(args).current_dir(dir).output().unwrap();
    assert!(st.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
    let rpath = (!cfg!(windows)).then(|| format!("-Wl,-rpath,{}", dir.display()));
    let st = Command::new(patc::codegen::host_cc()).args([c, lib]).args(RUNTIME_LIBS).args(rpath).args(["-o", "use"]).current_dir(dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("use")).current_dir(dir).output().unwrap();
    assert!(run.status.success(), "{:?}: {}{}", args, String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    lines_of(&run.stdout)
}

/// The first exported call of a library runs its top-level statements, in
/// a program's order (an imported module's first), once — two threads
/// making it together wait for them — and never `main`: static and shared,
/// dev and release, linked from C (fixed bug: an exported function reading
/// a module-level binding panicked, "undefined global").
#[test]
fn a_library_initialises_its_modules_at_the_first_exported_call() {
    let dir = library_dir("init");
    let shared = &shared_library("counts");
    let want = "shelf\ncounts\nthreads 306 306\nbump 1 3 4\nrate 1.50 2.50\ntable 25\nhistory shelf counts\n";
    for lib in ["libcounts.a", shared] {
        for flags in [&[][..], &["--release"][..]] {
            let mut args = vec!["counts.pat", "--lib", "-o", lib];
            args.extend(flags);
            assert_eq!(library_run(&dir, &args, "use.c", lib), want, "{:?}", args);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A library's top-level statement that calls C code which calls an
/// exported function back: the call runs, with the bindings made so far
/// (tests/data/library/callback.pat).
#[test]
fn a_library_called_back_while_it_initialises() {
    let dir = library_dir("callback");
    for flags in [&[][..], &["--release"][..]] {
        let mut args = vec!["callback.pat", "--lib", "-o", "libcallback.a"];
        args.extend(flags);
        assert_eq!(library_run(&dir, &args, "callback.c", "libcallback.a"), "host 21\nready\nfirst 12\nthen 23\n", "{:?}", args);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What tests/data/library/early.pat's `probe(n)` prints.
fn probe_shows(n: i64) -> String {
    format!("[{n}, c, true, none] [Some({n}), None] [Ok({n}), Err(no)] true ({n}, c, true)\ndrop {n}\n")
}

/// The runtime is ready at the first call that needs it, not when the
/// process starts: a C constructor that calls an exported function before
/// `main`, in a program (whose PAT_MEMSTATS counts the boxes made then)
/// and in a host of the library, static and shared (fixed bug: when the
/// constructor ran before the runtime's own, a segmentation fault).
#[test]
fn a_c_constructor_calls_an_export_before_main() {
    let dir = library_dir("early");
    let src = std::fs::read_to_string(dir.join("early.pat")).unwrap();
    let src = src
        .replace("class Seen:", "extern \"C\":\n    fn early_here() -> int\n\nclass Seen:")
        .replace("    print(\"main\", probe(7))", "    unsafe:\n        print(\"main\", probe(7), early_here())");
    std::fs::write(dir.join("linked.pat"), src).unwrap();
    for c in [&["-c", "early.c", "-o", "early.o"][..], &["-DHOST", "-c", "early.c", "-o", "host.o"][..]] {
        assert!(Command::new(patc::codegen::host_cc()).args(c).current_dir(&dir).status().unwrap().success());
    }
    assert!(Command::new(patc::codegen::host_ar()).args(["rcs", "libearly.a", "early.o"]).current_dir(&dir).status().unwrap().success());
    let shared = &shared_library("probe");
    let early = format!("{}early 6\n", probe_shows(5));
    for flags in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc"))
            .args(["linked.pat", "--link", "early", "-o", "linked"])
            .args(flags)
            .env("LIBRARY_PATH", &dir)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(st.status.success(), "{:?}: {}", flags, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("linked")).env("PAT_MEMSTATS", "1").output().unwrap();
        let err = String::from_utf8_lossy(&run.stderr).to_string();
        assert!(run.status.success(), "{:?}: {} {}", flags, run.status, err);
        assert_eq!(lines_of(&run.stdout), format!("{}{}main 8 1\n", early, probe_shows(7)), "{:?}", flags);
        assert!(err.contains(" class=2 "), "{:?}: {}", flags, err);
        for lib in ["libprobe.a", shared] {
            let mut args = vec!["early.pat", "--lib", "-o", lib];
            args.extend(flags);
            assert_eq!(library_run(&dir, &args, "host.o", lib), format!("{}{}host 7\n", early, probe_shows(6)), "{:?}", args);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The nine list, Option and Result methods that take a closure, called by
/// name on boxed receivers (tests/data/library/methods.c): the runtime
/// registers them itself.
#[test]
fn the_closure_methods_are_in_the_method_table() {
    let dir = library_dir("methods");
    let want = probe_shows(4)
        + "map [2, 3, 4]\nfilter [2, 3]\nfold 16\nmap Some(6)\nand_then Some(6)\nor_else 42\nmap Ok(8)\nmap_err Err(9)\nand_then Ok(8)\n";
    for flags in [&[][..], &["--release"][..]] {
        let mut args = vec!["early.pat", "--lib", "-o", "libprobe.a"];
        args.extend(flags);
        assert_eq!(library_run(&dir, &args, "methods.c", "libprobe.a"), want, "{:?}", args);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `--web` module's exports work before `_start` as after it (fixed bug:
/// a host that called one first read a small int as 0 and a char as no
/// char). Skipped without node or the WASI toolchain.
#[test]
fn a_web_modules_export_is_called_first() {
    if Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("no node: skipped");
        return;
    }
    let dir = library_dir("web_first");
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["early.pat", "-o", "e.wasm", "--target", "wasm", "--web"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        eprintln!("no WASI toolchain: skipped ({})", err.trim());
        return;
    }
    assert!(st.status.success(), "{}", err);
    // the module's writes to standard output, by the host's own fd_write
    let run = r#"const fs = require("fs");
let mem;
const fd_write = (fd, iovs, n, out) => {
  const v = new DataView(mem.buffer);
  let done = 0;
  for (let i = 0; i < n; i++) {
    const p = v.getUint32(iovs + 8 * i, true), len = v.getUint32(iovs + 8 * i + 4, true);
    fs.writeSync(fd, new Uint8Array(mem.buffer, p, len));
    done += len;
  }
  v.setUint32(out, done, true);
  return 0;
};
const zero = (a, b) => { const v = new DataView(mem.buffer); v.setUint32(a, 0, true); v.setUint32(b, 0, true); return 0; };
const host = { fd_write, environ_sizes_get: zero, args_sizes_get: zero, fd_fdstat_get: (fd, p) => { new Uint8Array(mem.buffer, p, 24).fill(0); return 0; } };
const wasi = new Proxy(host, { get: (h, k) => h[k] || (() => 0) });
WebAssembly.compile(fs.readFileSync("e.wasm")).then(m => WebAssembly.instantiate(m, { wasi_snapshot_preview1: wasi })).then(x => {
  mem = x.exports.memory;
  fs.writeSync(1, x.exports.probe(5n) + "\n");
  x.exports._start();
  fs.writeSync(1, x.exports.probe(6n) + "\n");
});"#;
    let out = Command::new("node").arg("-e").arg(run).current_dir(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{}6\n{}main 8\n{}7\n", probe_shows(5), probe_shows(7), probe_shows(6)), "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Python module's top-level statements run at the first call of one of
/// its functions, once. Skipped without python3-config.
#[test]
fn a_python_module_initialises_its_modules_at_the_first_call() {
    if Command::new("python3-config").arg("--includes").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipped: python3-config not available");
        return;
    }
    let dir = library_dir("pymodule");
    for flags in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["counts.pat", "--pymodule", "-o", "counts.so"]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let code = "import counts\nprint('imported', flush=True)\nr = [counts.bump(), counts.bump_twice(), counts.word_len(1), counts.total(), counts.history()]\nprint(r)";
        let run = Command::new("python3").args(["-c", code]).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "{}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        // the module's own prints and Python's go through two buffers
        let out = String::from_utf8_lossy(&run.stdout).to_string();
        assert!(out.starts_with("imported\n"), "{}", out);
        let mut lines: Vec<&str> = out.lines().skip(1).collect();
        lines.sort();
        assert_eq!(lines, ["[1, 3, 2, 6, 'shelf counts']", "counts", "shelf"], "{:?}", flags);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `patc --pymodule`: an export named like a std function (`column`,
/// std.dataframe's) links qualified inside the program and keeps its
/// name for Python, in both backends. Skipped without python3-config.
#[test]
fn a_python_module_export_named_like_std() {
    if Command::new("python3-config").arg("--includes").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipped: python3-config not available");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_pystd_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("cols.pat"),
        "\"\"\"Columns.\"\"\"\n\nexport def column(x: ndarray[float, 2], j: int) -> float:\n    \"\"\"A column's sum.\n\n    x: the values\n    j: the column\n    returns: the sum of column j\n    \"\"\"\n    return x[:, j].sum()\n",
    )
    .unwrap();
    for release in [false, true] {
        let mut args = vec!["cols.pat", "--pymodule", "-o", "cols.so"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let code = "import array, cols\nprint(cols.column(memoryview(array.array('d', [1.0, 2.0, 3.0, 4.0])).cast('B').cast('d', (2, 2)), 1))";
        let run = Command::new("python3").args(["-c", code]).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout), "6.0\n", "release={}", release);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.python's arrays: `py_eval_array` takes a Python buffer of the
/// expected element type and rank (array.array, a memoryview, a NumPy
/// array), read-only, and outlives Python's name for it; another type,
/// rank or layout is a ValueError naming the fix. `py_set_array` copies a
/// pat array (a strided view too) into a new NumPy array — checked where
/// the embedded Python has numpy. The same output in every mode. Skipped
/// without python3 >= 3.12.
#[test]
#[cfg_attr(windows, ignore = "std.python: not supported on Windows yet")]
fn embedded_python_exchanges_arrays() {
    let ok = Command::new("python3")
        .args(["-c", "import sys; sys.exit(0 if sys.version_info >= (3, 12) else 1)"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("skipped: python3 >= 3.12 not available");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_pyarrays_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.pat"), PY_ARRAYS).unwrap();
    let base = "[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]] 21.0\n[7, 8, 9]\n\
        ValueError(\"expected 2 dimensions for ndarray[float, 2], got 1\")\n\
        ValueError(\"expected elements of dtype float64 for ndarray[float, 2], got format 'f' of 4 bytes\")\n\
        ValueError(\"expected a C-contiguous array for ndarray[float, 2] (np.ascontiguousarray(x, dtype=np.float64) makes one), got <class 'list'>\")\n\
        ValueError(\"name 'nope' is not defined\")\n6.0\n";
    let with_numpy = format!(
        "{}('ndarray', 'float64', (2, 3))\n[[10.0, 40.0], [20.0, 50.0], [30.0, 60.0]]\n[[1.0, 4.0], [2.0, 5.0], [3.0, 6.0]]\n\
         ValueError(\"expected a C-contiguous array for ndarray[float, 2] (np.ascontiguousarray(x, dtype=np.float64) makes one), got <class 'numpy.ndarray'>\")\n",
        base
    );
    let without = format!("{}no numpy\n", base);
    let check = |out: &str, what: &str| {
        assert!(out == with_numpy || out == without, "{}: {}", what, out);
    };
    let (ok, first, err) = pat(&dir, &["run", "--interp", "a.pat"]);
    assert!(ok, "{}", err);
    check(&first, "interp");
    let (ok, out, err) = pat(&dir, &["run", "a.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, first, "jit");
    for release in [false, true] {
        let mut args = vec!["a.pat", "-o", "abin"];
        if release {
            args.push("--release");
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("abin")).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout), first, "release={}", release);
    }
    // the array is read-only: a write panics
    std::fs::write(dir.join("w.pat"), "\"\"\"Write.\"\"\"\n\nfrom std.python import py_eval_array\n\ndef main() throws ValueError:\n    \"\"\"Run.\n\n    throws ValueError: a Python error.\n    \"\"\"\n    var a: ndarray[int32, 1] = py_eval_array(\"__import__('array').array('i', [1, 2])\")?\n    a[0] = int32(5)\n").unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "wbin"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let run = Command::new(dir.join("wbin")).output().unwrap();
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("this ndarray is read-only"), "{}", String::from_utf8_lossy(&run.stderr));
    let (ok, _, err) = pat(&dir, &["run", "--interp", "w.pat"]);
    assert!(!ok && err.contains("this ndarray is read-only"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

const PY_ARRAYS: &str = r#""""Arrays through std.python."""

from std.python import py_run, py_eval, py_set_array, py_eval_array


def show(r: Result[ndarray[float, 2], ValueError]) -> none:
    """Print an array or the error.

    r: the result.
    """
    match r:
        case Ok(x):
            print(x)
        case Err(e):
            print(e)


def main() throws ValueError:
    """Run.

    throws ValueError: a Python error.
    """
    py_run("import array\nm = memoryview(array.array('d', [1.0, 2.0, 3.0, 4.0, 5.0, 6.0])).cast('B').cast('d', (2, 3))")?
    var a: ndarray[float, 2] = py_eval_array("m")?
    print(a, a.sum())
    var c: ndarray[int32, 1] = py_eval_array("array.array('i', [7, 8, 9])")?
    print(c)
    show(py_eval_array("array.array('d', [1.0])"))
    show(py_eval_array("array.array('f', [1.0] * 4)"))
    show(py_eval_array("[1.0]"))
    show(py_eval_array("nope"))
    py_run("del m")?
    print(a[1, 2])
    match py_run("import numpy as np"):
        case Ok(_):
            py_set_array("x", a)?
            py_run("y = (x * 10).T.copy()")?
            print(py_eval("type(x).__name__, str(x.dtype), x.shape")?)
            var y: ndarray[float, 2] = py_eval_array("y")?
            print(y)
            py_set_array("t", a.transpose())?
            print(py_eval("t.tolist()")?)
            show(py_eval_array("y.T"))
        case Err(_):
            print("no numpy")
"#;

/// A spawned task serving a socket under its own `block_on` while `main`
/// talks to it under another: the interpreter gives the other contexts a
/// turn before an executor pauses on its sockets (it hung there), so
/// both modes answer.
#[test]
fn a_task_serves_while_main_connects_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_serve_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.pat"), SERVE_TASK).unwrap();
    for args in [&["run", "s.pat"][..], &["run", "--interp", "s.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, "pong:ping\nping\n", "{:?}", args);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SERVE_TASK: &str = r#""""Server task and client main."""

from std.net import listen, connect, Listener


async def serve(l: Listener) -> str throws IoError:
    """Accept one connection and answer.

    l: the listener.
    returns: what it read.
    throws IoError: io.
    """
    var c = await l.accept()
    var got = await c.read(100)
    await c.write("pong:" + got)
    c.close()
    return got


async def ask(port: int) -> str throws IoError:
    """Connect and ask.

    port: the port.
    returns: the answer.
    throws IoError: io.
    """
    var c = await connect("127.0.0.1", port)
    await c.write("ping")
    var r = await c.read(100)
    c.close()
    return r


def server(l: Listener) -> str throws IoError:
    """The server, under its own block_on.

    l: the listener.
    returns: what it read.
    throws IoError: io.
    """
    return block_on(serve(l))


def main() throws IoError:
    """Run.

    throws IoError: io.
    """
    var l = listen("127.0.0.1", 0)?
    var port = l.port()
    var t = spawn server(l)
    print(block_on(ask(port)))
    print(t.join())
"#;

/// A `@kernel` may have the name of a std function (`matmul`, `inv`):
/// its companions `<name>__wgsl()` and `<name>__params(...)` are there,
/// in the program and imported from a module, and the WGSL entry point
/// keeps the kernel's name. The source and the words are made without a
/// GPU: `pat run`, `patc` and `patc --release`.
#[test]
#[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
fn kernel_named_like_a_std_function() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/gpu");
    let want = "true true\ntrue true\n[4294967295] [1073741824]\n";
    let (ok, out, err) = pat(&dir, &["run", "matmul.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want);
    let bin = std::env::temp_dir().join(format!("pat_cli_kernel_name_{}", std::process::id()));
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).arg("matmul.pat").arg("-o").arg(&bin).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(&bin).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{:?}", rel);
    }
    let _ = std::fs::remove_file(&bin);
    let _ = std::fs::remove_file(format!("{}.prog.o", bin.display()));
    let _ = std::fs::remove_file(format!("{}.core.o", bin.display()));
}

/// The interpreter loads and checks a program that names std.gpu, and
/// runs it up to the first std.gpu function that needs the compiled
/// runtime: `gpu()` raises `GpuError` saying that the interpreter has
/// no std.gpu (a program may catch it as a missing device); a function
/// of std.gpu that is plain pat (`f32_bits`) runs. A module with
/// `@kernel`s makes their WGSL and parameter words as the compiled
/// modes do (tests/data/gpu/matmul.pat); every program of examples/gpu
/// stops at its `gpu()`.
#[test]
fn interpreter_loads_std_gpu_programs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = std::env::temp_dir().join(format!("pat_cli_interp_gpu_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let no_gpu = "error: GpuError: the interpreter has no std.gpu: `gpu` runs compiled (`pat run`, `pat test`, `patc`)\n";
    std::fs::write(dir.join("g.pat"), INTERP_GPU).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "--interp", "g.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, "none\ncpu: the interpreter has no std.gpu: `gpu` runs compiled (`pat run`, `pat test`, `patc`)\n1065353216\n");
    std::fs::write(dir.join("h.pat"), INTERP_GPU.replace("print(device(false))", "print(device(true))")).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "--interp", "h.pat"]);
    assert!(!ok && out.is_empty() && err == no_gpu, "{}{}", out, err);
    let (ok, out, err) = pat(&root.join("tests/data/gpu"), &["run", "--interp", "matmul.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, "true true\ntrue true\n[4294967295] [1073741824]\n");
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("examples/gpu")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "pat")).collect();
    files.sort();
    for f in &files {
        let (ok, _, err) = pat(&dir, &["run", "--interp", &f.to_string_lossy()]);
        assert!(!ok && err.ends_with(no_gpu), "{}: {}", f.display(), err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const INTERP_GPU: &str = r#""""std.gpu named, run without a GPU."""

from std.gpu import GpuError, f32_bits, gpu

def device(on: bool) -> str throws GpuError:
    """The device's description, when asked.

    on: whether to open the device.
    returns: its description, or "none".
    throws GpuError: no device.
    """
    if on:
        return gpu().info()
    return "none"

def fallback() -> str:
    """The device, or the CPU.

    returns: its name.
    """
    try:
        return gpu().info()
    except GpuError as e:
        return "cpu: " + e.message()

def main() throws GpuError:
    """Print.

    throws GpuError: no device.
    """
    print(device(false))
    print(fallback())
    print(f32_bits(1.0))
"#;

/// The programs of examples/gpu need a GPU to run, so the sweep skips
/// them; each still passes the check (`pat check`, with the file as the
/// project's entry) and compiles (`patc`, which lowers every kernel to
/// WGSL), so they cannot rot unseen.
#[test]
#[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
fn gpu_examples_check_and_compile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = std::env::temp_dir().join(format!("pat_cli_gpu_examples_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("examples/gpu")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "pat")).collect();
    files.sort();
    assert!(files.len() >= 6, "{:?}", files);
    for f in &files {
        std::fs::write(base.join("pat.toml"), format!("[package]\nname = \"g\"\nentry = \"{}\"\n", f.display())).unwrap();
        let (ok, _, err) = pat(&base, &["check"]);
        assert!(ok, "pat check {}: {}", f.display(), err);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).arg(f).arg("-o").arg(base.join("bin")).current_dir(&base).output().unwrap();
        assert!(st.status.success(), "patc {}: {}", f.display(), String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A function reads a module-level binding of its module wherever the
/// binding is written (spec/modules.md, Namespaces).
/// tests/data/globals/forward.pat: functions, a nested function, a
/// method and a top-level lambda read bindings bound below them (a
/// list, a computed int, a float and a str constant, a dict, a `var`
/// changed): the four modes print the same. early_const.pat: a literal
/// constant read by a function that an earlier top-level statement
/// calls, before the constant's statement ran: the NameError naming the
/// binding in every mode.
#[test]
fn module_level_bindings_read_wherever_bound() {
    let dir = std::env::temp_dir().join(format!("pat_cli_forward_globals_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/globals");
    for f in ["forward.pat", "early_const.pat"] {
        std::fs::write(dir.join(f), std::fs::read_to_string(data.join(f)).unwrap()).unwrap();
    }
    let cases = [
        ("forward", true, "1.5 6.25 coeffs:3:100 11.5\n2 2\n", ""),
        ("early_const", false, "", "panic: NameError: undefined global `LIMIT`\n"),
    ];
    for (f, want_ok, want_out, want_err) in cases {
        let file = format!("{}.pat", f);
        for args in [&["run", "--interp", file.as_str()][..], &["run", file.as_str()][..]] {
            let (ok, out, err) = pat(&dir, args);
            assert_eq!((ok, out.as_str(), err.as_str()), (want_ok, want_out, want_err), "{:?}", args);
        }
        for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
            let exe = format!("{}_{}", f, bin);
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", &exe]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(&exe)).output().unwrap();
            let got = (run.status.success(), String::from_utf8_lossy(&run.stdout).to_string(), String::from_utf8_lossy(&run.stderr).to_string());
            assert_eq!((got.0, got.1.as_str(), got.2.as_str()), (want_ok, want_out, want_err), "{}", exe);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Initialisation order and literal conversions.
/// tests/data/globals/std_first.pat calls `main` at its top level, where
/// std.random's constants are read: the std module's top-level
/// statements run before the program's (spec/modules.md, Imports).
/// conversions.pat binds constants as numeric conversions of literals
/// after a top-level call, and two fixed-width `var` globals that a
/// function changes. The interpreter, `pat run`, patc (dev and release)
/// and the wasm target print the same.
#[test]
fn std_modules_initialize_first_and_conversions_fold() {
    let dir = std::env::temp_dir().join(format!("pat_cli_init_order_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/globals");
    let cases = [
        ("std_first", "14 15 true\n14 15 true\n"),
        ("conversions", "3 9223372036854775808 -1 1.5 3.0 7 255 -128 0.1 4294967295 0.25\n1 1 3.0 1.5 42 255 -127\n9223372036854775808 -1 1.5 3.0 7 255 -128 0.1 4294967297 1.0\n"),
    ];
    let wasm = Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success());
    for (f, want) in cases {
        let file = format!("{}.pat", f);
        std::fs::write(dir.join(&file), std::fs::read_to_string(data.join(&file)).unwrap()).unwrap();
        for args in [&["run", "--interp", file.as_str()][..], &["run", file.as_str()][..]] {
            let (ok, out, err) = pat(&dir, args);
            assert!(ok, "{:?}: {}", args, err);
            assert_eq!(out, want, "{:?}", args);
        }
        for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
            let exe = format!("{}_{}", f, bin);
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", &exe]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(&exe)).output().unwrap();
            assert!(run.status.success(), "{}: {}", exe, String::from_utf8_lossy(&run.stderr));
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", exe);
        }
        if wasm {
            let out = format!("{}.wasm", f);
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", &out, "--target", "wasm"]).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&st.stderr).to_string();
            if !st.status.success() && (err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
                continue;
            }
            assert!(st.status.success(), "{}", err);
            let run = Command::new("wasmtime").args(["run", out.as_str()]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", out);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A list of simd values: a literal, a repeat, an element
/// set (from the end too), insert, pop, iteration, clone, a slice,
/// extend, append, a dict of simd values, simd[uint64, 8] items, the
/// same in the four modes and on wasm.
#[test]
fn list_of_simd_values() {
    let dir = std::env::temp_dir().join(format!("pat_cli_list_simd_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/simd/list_of_simd.pat");
    std::fs::write(dir.join("ls.pat"), std::fs::read_to_string(src).unwrap()).unwrap();
    let want = "6 4 2\n1 6 64\n3 101 16\n440\n101 1\n2 6\n6 4\n7.0\n8 2\n7 21\n";
    for args in [&["run", "--interp", "ls.pat"][..], &["run", "ls.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, flags) in [("ls_dev", &[][..]), ("ls_rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["ls.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert!(run.status.success(), "{}: {}", bin, String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["ls.pat", "-o", "ls.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "ls.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `x = ...` in a function assigns the module's `x` (spec/modules.md,
/// Namespaces). tests/data/globals/assigned.pat: from a function above the
/// binding, a method, a nested function, a generator, a try's blocks and a
/// tuple's targets, twice in one function; the function's own names (a
/// parameter, a `var` local, an annotated one, a loop variable, a pattern's)
/// stay its own. closures.pat: the closures of the top level read the
/// module's bindings when they run, a loop's variable as each was made with.
/// tests/data/globals/modules: a function's locals named as another module's
/// bindings, three modules with a `g`.
#[test]
fn module_level_bindings_assigned_in_functions() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/globals");
    let src = |f: &str| std::fs::read_to_string(data.join(f)).unwrap();
    let want = "within 300\nlook 2\n12 [early]\n3 [B, c, d] Point(x = 42, y = 2)\n42 [m2]\n211 101 [m2, n100]\n3\n22 2.5 [t]\n51 22 2.5 [t] Point(x = 18, y = 0) {}\n77 22\n23\n{k: 2} 8\n0 0\n1 100\n2 200\n111 [ValueError(\"no\")]\n";
    runs_in_every_mode("assigned_globals", &src("assigned.pat"), want);
    let want = "[0, 100, 200]\n3 [100, 200, 300] [[101, 102, 103], [101, 102, 103], [101, 102, 103]]\n400 600\n11\n";
    runs_in_every_mode("closure_globals", &src("closures.pat"), want);
    let dir = std::env::temp_dir().join(format!("pat_cli_three_modules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["main.pat", "other.pat", "third.pat"] {
        std::fs::copy(data.join("modules").join(f), dir.join(f)).unwrap();
    }
    for (mode, mut c) in every_mode_commands(&dir, "main.pat") {
        let o = c.output().unwrap();
        let want = "34 1 [o] 5\n52 entry\n7 [o, p]\nchanged [1.5] 6 70 changed\n0 [] changed entry\n";
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A REPL's function assigns the bindings of the earlier inputs, from a
/// nested function too; one without `var` is refused.
#[test]
fn repl_functions_assign_earlier_bindings() {
    let dir = std::env::temp_dir();
    let input = "var n = 1\nT = [1]\ndef f():\n    n = 5\n    n += 1\n\nf()\nn\ndef g():\n    def h():\n        n = 50\n    h()\n\ng()\nn\ndef bad():\n    T = [2]\n\n";
    for args in [&["repl"][..], &["repl", "--interp"][..]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat"))
            .args(args)
            .current_dir(&dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut c.stdin.take().unwrap(), input.as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        for want in [">>> 6\n", ">>> 50\n", "cannot assign to immutable binding `T`"] {
            assert!(text.contains(want), "{:?}: {}", args, text);
        }
    }
}

/// A module-level binding without `var` is immutable in a function body
/// as at the top level (spec/ownership.md §2). tests/data/globals/reads.pat
/// reads them from functions, a method, lambdas and a nested function,
/// changes the `var` ones, and binds their names again (a parameter, a
/// `var` local, a loop variable, a pattern, a lambda's parameter, a
/// comprehension's variable): the four modes print the same. Each
/// change of an immutable one in a function (a mutating method, of the
/// binding or of a part of it, a store to an element, a rebinding of a
/// list or of a scalar, an argument to a `var` or an `own` parameter, a
/// lambda returning it, a return, another module's binding) fails the
/// check under `pat run`, `pat run --interp`, `patc` and `pat check`,
/// where the compiled modes changed the binding and the interpreter
/// stopped at run time.
#[test]
fn module_level_bindings_immutable_in_functions() {
    let dir = std::env::temp_dir().join(format!("pat_cli_imm_globals_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/globals/reads.pat")).unwrap();
    std::fs::write(dir.join("g.pat"), src).unwrap();
    let (ok, want, err) = pat(&dir, &["run", "--interp", "g.pat"]);
    assert!(ok, "{}", err);
    assert!(want.contains("[3, 1, 2, 4] [3, 1, 2] [[1, 2], [3]] {a: 1, b: 2} 10 hi [4, 5] 2 [one, two]\n"), "{}", want);
    let (ok, out, err) = pat(&dir, &["run", "g.pat"]);
    assert!(ok, "{}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["g.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let head = "\"\"\"Doc.\"\"\"\n\nT = [1, 2, 3]\nROWS = [[1], [2]]\nN = 5\n\ndef take(xs: own list[int]):\n    \"\"\"Doc.\n\n    xs: a list.\n    \"\"\"\n    print(xs)\n\ndef grow(xs: var list[int]):\n    \"\"\"Doc.\n\n    xs: a list.\n    \"\"\"\n    xs.append(1)\n\n";
    let main = |body: &str| format!("{}def f():\n    \"\"\"Doc.\"\"\"\n{}\n\ndef main():\n    \"\"\"Doc.\"\"\"\n    f()\n    print(T, N)\n", head, body);
    let rejected: Vec<(&str, String, &str, &str)> = vec![
        ("append", main("    T.append(4)"), "23:5", "cannot call mutating method `append` on immutable binding `T` (bound at line 3)\n  help: declare it with `var T = ...` (line 3)"),
        ("store", main("    T[0] = 9"), "23:5", "cannot index-assign to immutable binding `T` (bound at line 3)"),
        ("rebind", main("    T = [7, 8]"), "23:5", "cannot assign to immutable binding `T` (bound at line 3)\n  help: declare it with `var T = ...` (line 3)"),
        ("scalar", main("    N = 6"), "23:5", "cannot assign to immutable binding `N` (bound at line 5)"),
        ("part", main("    ROWS[0].append(3)"), "23:5", "cannot call mutating method `append` on immutable binding `ROWS` (bound at line 4)"),
        ("var_param", main("    grow(T)"), "23:10", "cannot mutably borrow immutable binding `T` (bound at line 3)"),
        ("own_param", main("    take(T)"), "23:10", "cannot move module-level binding `T` (bound at line 3)"),
        ("lambda", main("    g = lambda: T\n    g().append(1)"), "23:17", "a lambda cannot return module-level binding `T`"),
        ("returned", format!("{}def f() -> list[int]:\n    \"\"\"Doc.\n\n    returns: the table.\n    \"\"\"\n    return T\n\ndef main():\n    \"\"\"Doc.\"\"\"\n    var t = f()\n    t.append(1)\n    print(T)\n", head), "26:12", "cannot return module-level binding `T`"),
        ("module", "\"\"\"Doc.\"\"\"\n\nimport m\n\ndef main():\n    \"\"\"Doc.\"\"\"\n    m.TABLE.append(4)\n    print(m.TABLE)\n".to_string(), "7:5", "cannot call mutating method `append` on immutable binding `TABLE` (bound at line 3 of its module)\n  help: declare it with `var TABLE = ...` in its module (line 3)"),
    ];
    for (name, src, at, want) in &rejected {
        let p = dir.join(name);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("pat.toml"), format!("[package]\nname = \"{}\"\nentry = \"main.pat\"\n", name)).unwrap();
        std::fs::write(p.join("main.pat"), src).unwrap();
        std::fs::write(p.join("m.pat"), "\"\"\"Doc.\"\"\"\n\nTABLE = [1, 2]\n").unwrap();
        for args in [&["run", "main.pat"][..], &["run", "--interp", "main.pat"][..], &["check"][..]] {
            let (ok, _, err) = pat(&p, args);
            assert!(!ok, "{} {:?}: accepted", name, args);
            assert!(err.contains(want) && err.contains(&format!("main.pat:{}: error: ", at)), "{} {:?}: {}", name, args, err);
        }
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", "bin"]).current_dir(&p).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(!st.status.success() && !p.join("bin").exists(), "{} patc: accepted", name);
        assert!(err.contains(want) && err.contains(&format!("main.pat:{}: error: ", at)), "{} patc: {}", name, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A @kernel construct the WGSL emitter refuses is reported at its line
/// and column, like a checker error: `file:line:col: error:` under `pat
/// run`, `file: error: line:col:` from patc; the checker's own kernel
/// errors (`in`, a buffer's element type, a write to a buffer declared
/// without `var`) the same, the last under `pat check` too.
#[test]
#[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
fn kernel_errors_at_their_construct() {
    let dir = std::env::temp_dir().join(format!("pat_cli_kernel_errors_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = |params: &str, line: &str| {
        format!(
            "\"\"\"Kernel errors.\"\"\"\n\nfrom std.gpu import GpuBuffer\n\nN = 16\n\n@kernel\ndef k({}, id: simd[int, 4]):\n    \"\"\"The case.\n\n    a: the data.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n{}\n\ndef main():\n    \"\"\"Print it.\"\"\"\n    print(k__wgsl())\n",
            params, line
        )
    };
    let cases = [
        ("step", src("a: var GpuBuffer[float32]", "    for j in range(0, N, 0):\n        a[i] = 1.0"), "15:26", "range()'s step is zero"),
        ("pow", src("a: var GpuBuffer[int32]", "    a[i] = a[i] ** 17"), "15:12", "a @kernel computes an integer's `x ** k` for a literal k from 0 to 16"),
        ("big", src("a: GpuBuffer[float32]", "    var big = 5000000000"), "15:15", "the literal 5000000000 does not fit a kernel's int"),
        ("in", src("a: var GpuBuffer[float32]", "    if i in [1, 2]:\n        a[i] = 1.0"), "15:8", "a @kernel has no `in` or `not in`"),
        ("elem", src("a: var GpuBuffer[int]", "    a[i] = a[i] + 1"), "7:1", "@kernel `k`: parameter `a`: a kernel reads GpuBuffer[int] as 32-bit words: the host holds 8-byte ints, use GpuBuffer[int32]"),
        ("write", src("a: GpuBuffer[float32]", "    if i > 0:\n        a[i] += 1.0"), "16:9", "cannot write to the buffer `a`: a @kernel's buffer declared without `var` is read-only\n  help: declare it `a: var GpuBuffer[float32]`"),
    ];
    for (name, text, at, want) in &cases {
        let file = format!("{}.pat", name);
        std::fs::write(dir.join(&file), text).unwrap();
        let (ok, _, err) = pat(&dir, &["run", file.as_str()]);
        assert!(!ok, "{}: accepted", name);
        assert!(err.contains(&format!("{}:{}: error: {}", file, at, want)), "{}: {}", name, err);
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([file.as_str(), "-o", "bin"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(!st.status.success(), "{} patc: accepted", name);
        assert!(err.contains(&format!("{}:{}: error: {}", file, at, want)), "{} patc: {}", name, err);
    }
    // `pat check` (the checker, no WGSL) reports a write to a buffer
    // declared without `var` at the write
    std::fs::write(dir.join("pat.toml"), "[package]\nname = \"k\"\nentry = \"write.pat\"\n").unwrap();
    let (ok, _, err) = pat(&dir, &["check"]);
    assert!(!ok && err.contains("write.pat:16:9: error: cannot write to the buffer `a`"), "pat check: {}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A function with a result whose body can reach its end without a
/// `return` is a compile error in every mode, at the path that goes on
/// (fixed bug: `f(-5)` was 0 compiled and none interpreted).
#[test]
fn a_function_with_a_result_returns_on_every_path() {
    let dir = std::env::temp_dir().join(format!("pat_cli_end_without_return_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("f.pat"),
        "\"\"\"One on one side.\"\"\"\n\ndef f(x: int) -> int:\n    \"\"\"One for a positive x.\n\n    x: the value.\n    returns: one.\n    \"\"\"\n    if x > 0:\n        return 1\n\ndef main():\n    \"\"\"Call it on both sides.\"\"\"\n    print(f(5), f(-5))\n",
    )
    .unwrap();
    let want = "9:5: `f` can reach its end without a `return`: the `if` at line 9 has no `else` (when its condition is false, the path goes on to the end)\n  help: every path of a function with a result (`-> int`) ends in a `return` of its value, a `raise` or a `panic(...)`";
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok && out.is_empty(), "{:?}: accepted: {}", args, out);
        assert!(err.contains(&format!("f.pat:{}", want.replacen(": ", ": error: ", 1))), "{:?}: {}", args, err);
    }
    for extra in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin"]).args(extra).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(!st.status.success() && !dir.join("fbin").exists(), "patc {:?}: accepted", extra);
        assert!(err.contains(&format!("f.pat:{}", want.replacen(": ", ": error: ", 1))), "patc {:?}: {}", extra, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The float texts of a test: the two fields the compiled read_df once
/// misread (fractional digits past the 19th scaled the value; a mantissa
/// above 2^53 rounded twice), fixed hard cases, then decimal texts of 1 to
/// 25 digits with a point and an exponent from -350 to 350, and the
/// shortest repr of random doubles; each with its correctly rounded bits
/// (Rust's parse).
fn float_texts(n: usize) -> Vec<(String, u64)> {
    let mut out: Vec<String> = [
        "3.14159265358979323846",
        "81435393652414055e-12",
        "0.12345678901234567891",
        "0.1000000000000000055511151231257827",
        "123456789.123456789123",
        "9007199254740993.0",
        "9007199254740993e-5",
        "18446744073709551615.0",
        "1e-27",
        "9999999999999999999e27",
        "4.9e-324",
        "2.4703282292062328e-324",
        "1.7976931348623158e308",
        "1e309",
        "-0.0",
        ".5",
        "1.",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    while out.len() < n {
        let r = next();
        if r % 5 == 0 {
            let f = f64::from_bits(next());
            if f.is_finite() {
                out.push(format!("{:?}", f));
            }
            continue;
        }
        let k = (r >> 8) as usize % 25 + 1;
        let digits: String = (0..k).map(|_| char::from(b'0' + (next() % 10) as u8)).collect();
        let p = (r >> 16) as usize % (k + 1);
        let sign = if r >> 63 == 1 { "-" } else { "" };
        let text = match (r >> 24) % 3 {
            0 => format!("{}{}.{}", sign, &digits[..p], &digits[p..]),
            1 => format!("{}{}.{}e{}", sign, &digits[..p], &digits[p..], (r >> 32) as i64 % 30),
            _ => format!("{}{}.{}e{}", sign, &digits[..p], &digits[p..], (r >> 32) as i64 % 701 - 350),
        };
        out.push(if text.trim_start_matches('-') == "." { "0.5".to_string() } else { text });
    }
    out.into_iter().map(|s| {
        let b = s.parse::<f64>().unwrap().to_bits();
        (s, b)
    }).collect()
}

/// read_df's float columns and `p.parse_float` give the value float(s)
/// gives, correctly rounded (tests/data/csv/floats.pat): 20,000 texts in
/// the interpreter, 2,000,000 in the JIT and both compiled backends.
#[test]
fn csv_floats_read_as_float_reads_them() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/csv/floats.pat")).unwrap();
    for (n, modes) in [(20_000, &["interp", "jit", "clif", "llvm"][..]), (2_000_000, &["jit", "clif", "llvm"][..])] {
        let dir = std::env::temp_dir().join(format!("pat_cli_csv_floats_{}_{}", n, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("t.pat"), &src).unwrap();
        let mut csv = String::from("x,hi,lo\n");
        for (s, b) in float_texts(n) {
            csv.push_str(&format!("{},{},{}\n", s, b >> 32, b & 0xffff_ffff));
        }
        std::fs::write(dir.join("f.csv"), csv).unwrap();
        let want = format!("{} fields: 0 differ through read_df, 0 through parse_float\n", n);
        for mode in modes {
            let out = match *mode {
                "interp" | "jit" => {
                    let mut a = vec!["run", "t.pat"];
                    if *mode == "interp" {
                        a.insert(1, "--interp");
                    }
                    Command::new(env!("CARGO_BIN_EXE_pat")).args(&a).current_dir(&dir).output().unwrap()
                }
                _ => {
                    let mut a = vec!["t.pat", "-o", "t"];
                    if *mode == "llvm" {
                        a.push("--release");
                    }
                    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(&a).current_dir(&dir).output().unwrap();
                    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
                    Command::new(dir.join("t")).current_dir(&dir).output().unwrap()
                }
            };
            assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{} texts, {}: {}", n, mode, String::from_utf8_lossy(&out.stderr));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `float(s)`, `s.parse_float()` and `p.parse_float(i, j)` give the same
/// bits for every NaN and infinity spelling `float()` accepts: "-nan" is
/// the NaN with the sign bit set, 0xfff8000000000000 (fixed bug: both
/// `parse_float`s gave 0x7ff8000000000000, and on wasm `float("-nan")`
/// too); the interpreter, the JIT, a dev and a release build and, where
/// wasmtime and the WASI toolchain are installed, the wasm target print
/// the same lines (tests/data/str/parse_float_nan.pat).
/// `m.f` after `import std.json as m` is std.json's `f` in a module that
/// defines its own `f` (an adapter wrapping the std function under its
/// name): the module's `json_loads` counts the keys that std.json's
/// `json_loads` reads, in the interpreter (which loads the alias of a std
/// module written in pat), the JIT, and dev and release builds.
#[test]
fn a_std_module_alias_reaches_the_std_name_the_module_also_defines() {
    let dir = std::env::temp_dir().join(format!("pat_cli_stdalias_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.pat"),
        "\"\"\"An alias of std.json, and a function of one of its names.\"\"\"\n\nimport std.json as sj\n\n\
         def json_loads(text: str) -> int throws ValueError:\n    \"\"\"The number of keys.\n\n    text: the text.\n    returns: it.\n    throws ValueError: not JSON.\n    \"\"\"\n    return len(sj.json_loads(text).as_dict().unwrap())\n\n\
         def main() throws ValueError:\n    \"\"\"Print it, and a value through the alias.\n\n    throws ValueError: not JSON.\n    \"\"\"\n    print(json_loads(\"{\\\"a\\\": 1, \\\"b\\\": 2}\"))\n    print(sj.json_dumps(sj.json_loads(\"[1, 2]\")))\n",
    )
    .unwrap();
    let want = "2\n[1, 2]\n";
    let (ok, out, err) = pat(&dir, &["run", "--interp", "a.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "a.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!((run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref()), (true, want), "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_float_keeps_the_sign_of_a_nan_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_nansign_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/str");
    std::fs::write(dir.join("n.pat"), std::fs::read_to_string(data.join("parse_float_nan.pat")).unwrap()).unwrap();
    let want = "\
        nan 7ff8000000000000 7ff8000000000000 7ff8000000000000 true\n\
        NaN 7ff8000000000000 7ff8000000000000 7ff8000000000000 true\n\
        -nan fff8000000000000 fff8000000000000 fff8000000000000 true\n\
        +nan 7ff8000000000000 7ff8000000000000 7ff8000000000000 true\n\
        -NAN fff8000000000000 fff8000000000000 fff8000000000000 true\n\
        inf 7ff0000000000000 7ff0000000000000 7ff0000000000000 true\n\
        -inf fff0000000000000 fff0000000000000 fff0000000000000 true\n\
        +Inf 7ff0000000000000 7ff0000000000000 7ff0000000000000 true\n\
        infinity 7ff0000000000000 7ff0000000000000 7ff0000000000000 true\n\
        -Infinity fff0000000000000 fff0000000000000 fff0000000000000 true\n\
        -1.5 bff8000000000000 bff8000000000000 bff8000000000000 true\n\
        0 0000000000000000 0000000000000000 0000000000000000 true\n\
        -0 8000000000000000 8000000000000000 8000000000000000 true\n\
        fff8000000000000\n";
    let (ok, out, err) = pat(&dir, &["run", "--interp", "n.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "n.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["n.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want, ""),
            "{}",
            bin
        );
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["n.pat", "-o", "n.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "n.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `cmd` with each of `cases` as its last argument, eight at a time:
/// each run's (success, stdout and stderr).
fn run_cases(cmd: &[&str], dir: &PathBuf, cases: &[String]) -> Vec<(bool, String)> {
    let mut res = Vec::new();
    for chunk in cases.chunks(8) {
        let kids: Vec<_> = chunk
            .iter()
            .map(|c| Command::new(cmd[0]).args(&cmd[1..]).arg(c).current_dir(dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap())
            .collect();
        for k in kids {
            let o = k.wait_with_output().unwrap();
            res.push((o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))));
        }
    }
    res
}

#[test]
fn a_float_beyond_an_integer_type_panics_in_every_mode() {
    // every float type into every integer type: the last values that fit
    // at both ends convert by truncation, the first beyond them (2^63 for
    // int) and NaN panic with an integer overflow
    let dir = std::env::temp_dir().join(format!("pat_cli_f2i_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/values");
    std::fs::write(dir.join("f.pat"), std::fs::read_to_string(data.join("float_to_int.pat")).unwrap()).unwrap();
    let want = std::fs::read_to_string(data.join("float_to_int.out")).unwrap();
    let cases: Vec<String> = (0..96).map(|k| k.to_string()).collect();
    let pat_bin = env!("CARGO_BIN_EXE_pat");
    let mut modes: Vec<(&str, Vec<String>)> = vec![
        ("interp", vec![pat_bin.into(), "run".into(), "--interp".into(), "f.pat".into()]),
        ("jit", vec![pat_bin.into(), "run".into(), "f.pat".into()]),
    ];
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        modes.push((bin, vec![dir.join(bin).to_string_lossy().to_string()]));
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "f.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            modes.push(("wasm", vec!["wasmtime".into(), "run".into(), "f.wasm".into()]));
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    for (mode, cmd) in &modes {
        let cmd: Vec<&str> = cmd.iter().map(|s| s.as_str()).collect();
        let fit = Command::new(cmd[0]).args(&cmd[1..]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&fit.stdout), want, "{}", mode);
        assert!(fit.status.success(), "{}: {}", mode, String::from_utf8_lossy(&fit.stderr));
        for (k, (ok, out)) in run_cases(&cmd, &dir, &cases).into_iter().enumerate() {
            assert_eq!((ok, out.as_str()), (false, "panic: RuntimeError: integer overflow\n"), "{} case {}", mode, k);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// read_df reads nan, inf and infinity, signed and in any case, as floats
/// with float(s)'s bits (tests/data/csv/nan_inf.pat, with na_values=[]);
/// NA, an empty field and a longer or shorter word keep a column str
///. With pandas' NA words nan, -nan and NaN are missing (the
/// NaN 0x7ff8000000000000) and NA and an empty field leave a column float.
#[test]
fn read_df_reads_nan_and_infinity_as_floats_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_df_nan_inf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/csv");
    std::fs::write(dir.join("t.pat"), std::fs::read_to_string(data.join("nan_inf.pat")).unwrap()).unwrap();
    std::fs::write(dir.join("n.csv"), std::fs::read_to_string(data.join("nan_inf.csv")).unwrap()).unwrap();
    let want = std::fs::read_to_string(data.join("nan_inf.out")).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "--interp", "t.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want.as_str(), ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "t.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want.as_str(), ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want.as_str(), ""),
            "{}",
            bin
        );
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "t.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `prog` of tests/data/table in a copy of that directory in the
/// interpreter, the JIT, a dev and a release build (each with 1 and 4
/// threads) and on wasm (where wasmtime and a WASI sysroot are present):
/// each prints the text of `want` (a file of the directory).
fn table_in_every_mode(prog: &str, want: &str) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/table");
    let want = std::fs::read_to_string(src.join(want)).unwrap();
    let stem = prog.trim_end_matches(".pat");
    let dir = std::env::temp_dir().join(format!("pat_cli_table_{}_{}", stem, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    let (ok, out, err) = pat(&dir, &["run", "--interp", prog]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want.as_str(), ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", prog]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want.as_str(), ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([prog, "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", bin, String::from_utf8_lossy(&st.stderr));
        for threads in ["1", "4"] {
            let run = Command::new(dir.join(bin)).env("PAT_THREADS", threads).current_dir(&dir).output().unwrap();
            assert_eq!(
                (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
                (true, want.as_str(), ""),
                "{} with {} threads",
                bin,
                threads
            );
        }
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([prog, "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "t.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.table's line readers (tests/data/table/lines.pat): the lines of
/// files with a byte-order mark, CRLF and LF ends, empty lines, a line of
/// `\r`s and a last line without its newline, read by 1 to 1,000 readers
/// over meeting byte ranges from offset 0 and from past the first line,
/// are the lines `split` finds, with their offsets; a LineIndex built by
/// 7 tasks equals one pass and reads its lines back; scan_floats and
/// scan_values read empty fields, runs of eight empty fields, NA, -0, 0,
/// 1e400, -nan and blanks as their grammar says.
#[test]
fn table_line_readers_in_every_mode() {
    table_in_every_mode("lines.pat", "lines.out");
}

/// Files opened, read, written and closed by 8 tasks at once
/// (tests/data/table/files_in_tasks.pat): std.fs's flush of every stream
/// before an open and another task's fclose take the C library's stream
/// list and a stream's lock in opposite orders, so both go through one
/// mutex (pat_files_settle, pat_fclose); std.table's readers hold
/// descriptors with no stream.
#[test]
fn files_in_tasks_in_every_mode() {
    table_in_every_mode("files_in_tasks.pat", "files_in_tasks.out");
}

/// Two tasks open the two ends of a named pipe: each open waits for the
/// other, so neither holds the runtime's stream lock (pat_fopen). The
/// interpreter runs tasks one after the other, so compiled modes only.
#[cfg(unix)]
#[test]
fn a_named_pipe_between_tasks_in_every_compiled_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fifo_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fifo.pat"), FIFO_PAT).unwrap();
    let mut cmds = vec![(env!("CARGO_BIN_EXE_pat").to_string(), vec!["run", "fifo.pat"])];
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["fifo.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", bin, String::from_utf8_lossy(&st.stderr));
        cmds.push((dir.join(bin).to_string_lossy().to_string(), vec![]));
    }
    for (exe, args) in cmds {
        let out_file = std::fs::File::create(dir.join("out.txt")).unwrap();
        let mut run = Command::new(&exe).args(&args).current_dir(&dir).stdout(out_file).spawn().unwrap();
        let start = std::time::Instant::now();
        let status = loop {
            if let Some(st) = run.try_wait().unwrap() {
                break st;
            }
            if start.elapsed().as_secs() > 60 {
                run.kill().unwrap();
                run.wait().unwrap();
                panic!("{}: the two ends wait on each other", exe);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(status.success(), "{}", exe);
        assert_eq!(std::fs::read_to_string(dir.join("out.txt")).unwrap(), "through\n", "{}", exe);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
const FIFO_PAT: &str = r#""""Two tasks open the two ends of a named pipe."""

from std.process import run_process
from std.task import set_threads

def side(i: int) -> str throws IoError:
    """One end.

    i: 0 reads, 1 writes.
    returns: what was read.
    throws IoError: the pipe cannot be opened.
    """
    if i == 0:
        return read_file("p.fifo")?
    write_file("p.fifo", "through")?
    return ""

def main() throws IoError:
    """Run both ends.

    throws IoError: the pipe cannot be opened.
    """
    set_threads(4)
    run_process(["mkfifo", "p.fifo"])?
    print("".join(par_map([0, 1], lambda i: side(i))))
    remove("p.fifo")?
"#;

/// read_df against pandas 3.1's read_csv (tests/data/table/expected.txt,
/// written by make_expected.py): quoted fields (separators, line breaks,
/// doubled quotes, text after the closing quote, a quote inside an
/// unquoted field), pandas' NA words and none, a byte-order mark, CRLF
/// and lone CR ends, blank and whitespace lines, short records, empty and
/// repeated header names, int and float grammars (blanks around, signs,
/// int64's ends, ints beyond it, 1e400, subnormals, -0), tab, semicolon,
/// pipe and space separators, no header, bools in any case, text beyond
/// ASCII, an empty file, a header alone, custom NA words, `only`, a table
/// of 301 columns, a record longer than the header and a quote left open
/// (ValueError); then files of several chunks whose columns' types are
/// decided late and whose quoted fields hold line breaks
/// (chunks_expected.txt), in every mode, with 1 and 4 threads.
#[test]
fn read_df_matches_pandas_in_every_mode() {
    table_in_every_mode("frames.pat", "expected.txt");
    table_in_every_mode("chunks.pat", "chunks_expected.txt");
}

/// Runs tests/data/`rel` in the interpreter, the JIT, a dev and a release
/// build and on wasm (where wasmtime and a WASI sysroot are present): each
/// prints `want` and succeeds.
fn same_in_every_mode(rel: &str, want: &str) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(rel);
    let stem = src.file_stem().unwrap().to_string_lossy().to_string();
    let dir = std::env::temp_dir().join(format!("pat_cli_modes_{}_{}", stem, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), std::fs::read_to_string(&src).unwrap()).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "--interp", "t.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "interp");
    let (ok, out, err) = pat(&dir, &["run", "t.pat"]);
    assert_eq!((ok, out.as_str(), err.as_str()), (true, want, ""), "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", bin, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        assert_eq!(
            (run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()),
            (true, want, ""),
            "{}",
            bin
        );
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "t.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A method passed as a function value (`apply(b.shape)`, `var g =
/// b.shape`, `ints.add` to a generic `each`, a method of an enum, of a
/// generic class, one that throws) runs in every mode, holding the
/// receiver its expression gave when it was taken (fixed bug: the
/// compiled modes panicked with "AttributeError: no such field").
#[test]
fn a_method_value_runs_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/classes/method_values.out")).unwrap();
    same_in_every_mode("classes/method_values.pat", &want);
}

/// A method's omitted, keyword and explicit arguments reach it through
/// every receiver (tests/data/classes/receiver_defaults.pat): a Mutex
/// guard, RwLock read and write guards, an Arc, an Rc, an Arc of a
/// Mutex's guard, a borrowed `var` or shared parameter, a bounded type
/// parameter (a function's, a generic class field's), and a method value
/// taken through a guard (fixed bug: through a guard or an Arc/Rc the
/// compiled modes passed no defaults, and segfaulted or read garbage;
/// every mode dropped keyword arguments there and on a bounded type
/// parameter; a method value through a guard panicked with
/// "AttributeError: no such field").
#[test]
fn method_defaults_and_keywords_through_every_receiver_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/classes/receiver_defaults.out")).unwrap();
    same_in_every_mode("classes/receiver_defaults.pat", &want);
}

/// A call through a lock guard has its arguments checked against the
/// inner value's method, as on the value itself: a keyword's type, an
/// unknown keyword, a missing argument, one given twice.
#[test]
fn a_call_through_a_guard_checks_its_keywords() {
    let dir = std::env::temp_dir().join(format!("pat_cli_guard_kw_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let head = "\"\"\"G.\"\"\"\n\nfrom std.sync import Mutex\n\nclass S:\n    \"\"\"S.\n\n    k: k.\n    \"\"\"\n\n    k: int\n\n    def g(self, a: int, bits: int = 32) -> int:\n        \"\"\"G.\n\n        a: a.\n        bits: b.\n        returns: r.\n        \"\"\"\n        return a + bits\n\ndef main():\n    \"\"\"M.\"\"\"\n    var m = Mutex(S(1))\n    var g = m.lock()\n    print(";
    for (call, want) in [
        ("g.g(5, bits = \"x\")", "expected int, found str"),
        ("g.g(5, nope = 1)", "no parameter `nope`"),
        ("g.g(bits = 1)", "missing argument `a` to `S.g`"),
        ("g.g(5, a = 1)", "`a` is given twice"),
    ] {
        std::fs::write(dir.join("t.pat"), format!("{}{})\n", head, call)).unwrap();
        let (ok, _, err) = pat(&dir, &["run", "--interp", "t.pat"]);
        assert!(!ok && err.contains(want), "{}: {}", call, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `ptr[simd[T, N]]` over a type parameter T compiles: a function with
/// value parameters whose body needs T concrete is instanced at T's type
/// as well as at its values, the need followed through a call of another
/// such function (tests/data/values/ptr_simd_generic.pat; fixed bug: "a
/// ptr[simd[T, N]] needs T a number type and N known" in the compiled
/// modes).
#[test]
fn a_ptr_to_a_simd_of_a_type_parameter_runs_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/values/ptr_simd_generic.out")).unwrap();
    same_in_every_mode("values/ptr_simd_generic.pat", &want);
}

/// tests/data/borrowing/ptr_field_store.pat: `q[i].field = v`, `q[i].field
/// op= v` and `q[i].xs[j] = v` through an immutable `ptr` parameter are
/// stores through the pointer; every mode prints the same line.
#[test]
fn a_field_write_through_a_ptr_parameter_runs_in_every_mode() {
    same_in_every_mode("borrowing/ptr_field_store.pat", "126 0.375 [8, 2] 3 [5]\n");
}

/// A store through a pointer to a `@copy` class writes the memory, whatever
/// the class's size, field types and nesting (fixed bug: a field store into
/// a class held as its words was lost in the compiled modes, and refused by
/// the interpreter through an immutable binding), and a value read out of
/// it is a copy (tests/data/borrowing/ptr_copy_class.pat).
#[test]
fn a_store_through_a_ptr_to_a_copy_class_writes_memory_in_every_mode() {
    same_as_its_out("borrowing/ptr_copy_class");
}

/// A pointer's element is a place a `var` parameter and a `var self` method
/// change: in place (tests/data/borrowing/ptr_var_places.pat), or by a new
/// value of any type written back, a list's element's field too
/// (ptr_var_new_value.pat; fixed bug: the compiled modes lost both).
#[test]
fn a_ptr_element_is_the_place_of_a_var_parameter_in_every_mode() {
    same_as_its_out("borrowing/ptr_var_places");
    same_as_its_out("borrowing/ptr_var_new_value");
}

/// A dict's element is a place too: of every value and key type
/// (tests/data/borrowing/dict_var_new_value.pat), nested, in a field, the
/// callee a name, a function value, a method, raising or not
/// (dict_var_places.pat; fixed bug: the compiled modes lost the new value).
#[test]
fn a_dict_element_is_the_place_of_a_var_parameter_in_every_mode() {
    same_as_its_out("borrowing/dict_var_new_value");
    same_as_its_out("borrowing/dict_var_places");
}

/// A dict's element given to a call that panics
/// (tests/data/borrowing/dict_var_panic.pat): the plain read's error for a
/// missing key; the new value and the one the dict holds each go once.
#[test]
fn a_dict_element_given_to_a_call_that_panics_goes_once_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_dict_var_panic_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/dict_var_panic.pat"), dir.join("t.pat")).unwrap();
    let cases = [
        ("missing", "drop 1\n", "panic: KeyError: key not found: b\n"),
        ("function", "drop 9\ndrop 1\n", "panic: stop\n"),
        ("field", "drop 9\ndrop 1\n", "panic: stop\n"),
        ("method", "drop 5\ndrop 1\n", "panic: bad\n"),
        ("option", "drop 8\ndrop 1\n", "panic: option\n"),
    ];
    for (mode, mut cmd) in every_mode_commands(&dir, "t.pat") {
        // (the case is the last argument)
        let base: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_owned()).collect();
        let program = cmd.get_program().to_owned();
        for (case, out, err) in cases {
            cmd = Command::new(&program);
            let run = cmd.args(&base).arg(case).current_dir(&dir).output().unwrap();
            assert_eq!((run.status.success(), String::from_utf8_lossy(&run.stdout).as_ref(), String::from_utf8_lossy(&run.stderr).as_ref()), (false, out, err), "{} {}", mode, case);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The place a call may give a new value is evaluated once, before the
/// call (tests/data/borrowing/var_place_once.pat; fixed bug: the
/// interpreter evaluated its index again to write the value).
#[test]
fn a_var_argument_s_place_is_evaluated_once_in_every_mode() {
    same_as_its_out("borrowing/var_place_once");
}

/// `same_in_every_mode` of tests/data/`stem`.pat, printing its `.out`.
fn same_as_its_out(stem: &str) {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/{}.out", stem))).unwrap();
    same_in_every_mode(&format!("{}.pat", stem), &want);
}

/// `c in s` of a char and a str is true when s holds c, as Python's (fixed
/// bug: the interpreter answered false and the compiled modes crashed),
/// and `in` searches the other containers in every mode: a list, a set, a
/// dict's keys, a tuple literal, a range, a class's own `contains`, a
/// generator, an Arc's value, an int among floats
/// (tests/data/str/char_in.pat).
#[test]
fn char_in_str_and_the_other_searches_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/str/char_in.out")).unwrap();
    same_in_every_mode("str/char_in.pat", &want);
}

/// `x in c` evaluates `x` first, then `c`, as Python's, for a class's own
/// `contains`, a list, a set, a dict, a str, a range, a generator and a
/// tuple literal, in a condition, a while condition, an `and` and a
/// filter (fixed bug: the container came first in every mode for a
/// class's `contains`, and in the compiled modes for the library's
/// searches) (tests/data/chains/in_order.pat).
#[test]
fn an_in_evaluates_its_item_first_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/chains/in_order.out")).unwrap();
    same_in_every_mode("chains/in_order.pat", &want);
}

/// `x in c` in a generic instanced with an item of another type than the
/// container's elements is false, but an int among floats (fixed bug: the
/// compiled modes converted the item to the element type, so a dict or a
/// 5 was found among `[true]`; the interpreter did not find 1 among
/// `[1.0]`); a tuple there is searched field by field (fixed bug: the
/// compiled modes panicked, "argument of `in` is not a container")
/// (tests/data/values/in_other_type.pat).
#[test]
fn an_in_of_an_item_of_another_type_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/values/in_other_type.out")).unwrap();
    same_in_every_mode("values/in_other_type.pat", &want);
}

/// String and char escapes are Python's in every mode: `\a \b \v \f`,
/// octal `\ooo`, `\U` with eight hex digits; an unknown escape keeps its
/// backslash, a raw string every backslash (tests/data/str/escapes.pat).
#[test]
fn string_escapes_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/str/escapes.out")).unwrap();
    same_in_every_mode("str/escapes.pat", &want);
}

/// `isdigit`, `isdecimal`, `isnumeric`, `isalpha`, `isalnum`, `isspace`,
/// `isupper` and `islower` of a str and of a char: Python's on ASCII text,
/// a character beyond ASCII in no class (tests/data/str/classify.pat).
#[test]
fn str_and_char_classifications_in_every_mode() {
    let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/str/classify.out")).unwrap();
    same_in_every_mode("str/classify.pat", &want);
}

/// An `in` the backends cannot search is a compile error at the operand
/// at fault, in every mode: a str looks for a str or a char, a container
/// for its element type, and a value that is no container names the
/// `contains` method that makes it one.
#[test]
fn an_in_of_mismatched_types_is_a_compile_error() {
    let dir = std::env::temp_dir().join(format!("pat_cli_in_errors_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        ("1 in \"abc\"", "a.pat:5:11: error: `in` of a str looks for a str or a char, not int"),
        ("\"a\" in [1, 2]", "a.pat:5:11: error: `in` of list[int]: it holds int, not str"),
        ("'a' in [\"a\"]", "a.pat:5:11: error: `in` of list[str]: it holds str, not char\n  help: a single-quoted literal of one character is a `char`"),
        ("\"a\" in {1: 2}", "a.pat:5:11: error: `in` of dict[int, int]: its keys are int, not str"),
        ("\"a\" in range(3)", "a.pat:5:11: error: `in` of range: it holds int, not str"),
        ("1 in 5", "a.pat:5:16: error: `in` searches a str, a list, a set, a dict's keys, a range or an iterator, not int"),
        ("1 in Some(1)", "a.pat:5:16: error: `in` searches a str, a list, a set, a dict's keys, a range or an iterator, not Option[int]"),
    ];
    for (expr, want) in cases {
        std::fs::write(dir.join("a.pat"), format!("\"\"\"I.\"\"\"\n\ndef main():\n    \"\"\"M.\"\"\"\n    print({})\n", expr)).unwrap();
        for args in [&["run", "a.pat"][..], &["run", "--interp", "a.pat"][..]] {
            let (ok, out, err) = pat(&dir, args);
            assert!(!ok && out.is_empty() && err.contains(want), "{}: {:?}: {}", expr, args, err);
        }
        let c = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "--check"]).current_dir(&dir).output().unwrap();
        assert!(!c.status.success() && String::from_utf8_lossy(&c.stderr).contains(want), "{}: {}", expr, String::from_utf8_lossy(&c.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.stats' qnorm of the smallest p: its Halley step multiplied by
/// exp(x^2 / 2), which overflows below p = 1e-310, and gave NaN (0 * inf)
/// there (subnormal p); it goes through the logarithm now, in
/// every mode (R: qnorm(1e-310) is -37.66306033194952, qnorm(5e-324)
/// -38.46740561714434; pnorm's result is subnormal there, hence the last
/// digits).
#[test]
fn qnorm_of_the_smallest_probabilities_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_qnorm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("q.pat"),
        "\"\"\"qnorm.\"\"\"\n\nfrom std.stats import qnorm\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(qnorm(1e-300), qnorm(1e-310), qnorm(5e-324), qnorm(0.025))\n",
    )
    .unwrap();
    let want = "-37.0470962993612 -37.663060331949524 -38.46740568497968 -1.9599639845400556\n";
    for args in [&["run", "q.pat"][..], &["run", "--interp", "q.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["q.pat", "-o", "qbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "patc {:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("qbin")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "patc {:?}", rel);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run pat with a deadline: a pool that hangs fails the test instead of
/// hanging cargo (the child is killed at the deadline).
fn pat_within(dir: &PathBuf, args: &[&str], secs: u64) -> (bool, String, String) {
    use std::io::Read;
    let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("cannot run pat");
    // the pipes drained meanwhile: a full one would stall the child
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let ro = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let re = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if start.elapsed().as_secs() >= secs {
            let _ = child.kill();
            let _ = child.wait();
            panic!("pat {:?} still running after {} s", args, secs);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    (status.success(), ro.join().unwrap(), re.join().unwrap())
}

/// A task queued while a temporary worker lingers starts on the idle
/// permanent worker. One worker runs a task the program's thread joins,
/// so a temporary worker stands in and runs the task queued behind it;
/// the join ends while the stand-in still runs, so the stand-in then
/// lingers declining work (more stand-ins than waiters). Every round
/// queues a task then while the program's thread polls for its effect
/// (it never joins: nothing else would wake a worker). In `pat run`, and
/// under `pat test` (each test in a forked child), with many small tasks
/// spawned and joined, nested, and par_map's.
#[test]
fn a_task_queued_beside_a_lingering_worker_starts() {
    let dir = std::env::temp_dir().join(format!("pat_pool_wakes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = r#"from std.sync import Atomic
from std.task import par_map, set_threads
from std.time import perf_counter

def __long(started: Atomic, release: Atomic):
    """Run until released.

    started: set once running.
    release: waited for.
    """
    started.store(1)
    while release.load() == 0:
        pass

def __short(release: Atomic):
    """Release the long task.

    release: set.
    """
    release.store(1)

def __mark(done: Atomic):
    """Mark.

    done: set.
    """
    done.store(1)

def wake_round() -> bool:
    """A stand-in made for a join and left lingering, then a task queued.

    returns: whether the task started within ten seconds.
    """
    var started = Atomic(0)
    var release = Atomic(0)
    var a = spawn __long(started.clone(), release.clone())
    while started.load() == 0:
        pass
    var b = spawn __short(release.clone())
    a.join()
    b.join()
    var done = Atomic(0)
    var c = spawn __mark(done.clone())
    var t0 = perf_counter()
    while done.load() == 0:
        if perf_counter() - t0 > 10.0:
            c.detach()
            return false
    c.join()
    return true

def rounds() -> int:
    """The rounds, on one worker.

    returns: the first round whose task did not start, -1 when all did.
    """
    set_threads(1)
    for i in range(200):
        if not wake_round():
            return i
    return -1

def __leaf(n: int) -> int:
    """A small task.

    n: a number.
    returns: its double.
    """
    return 2 * n

def __node(n: int) -> int:
    """A task joining two.

    n: a number.
    returns: the sum of its leaves.
    """
    var x = spawn __leaf(n)
    var y = spawn __leaf(n + 1)
    return x.join() + y.join()

def many() -> int:
    """Many small tasks, nested, and par_map's.

    returns: their total.
    """
    var s = 0
    for r in range(20):
        var ts: list[Task[int]] = []
        for i in range(50):
            ts.append(spawn __node(i))
        for t in ts:
            s += t.join()
        for v in par_map(list(range(100)), __leaf):
            s += v
    return s
"#;
    let main = format!("\"\"\"The pool's wakes.\"\"\"\n\n{}\ndef main():\n    \"\"\"Run.\"\"\"\n    print(rounds(), many())\n", lib);
    std::fs::write(dir.join("wakes.pat"), main).unwrap();
    let (ok, out, err) = pat_within(&dir, &["run", "wakes.pat"], 120);
    assert!(ok, "{}", err);
    assert_eq!(out, "-1 298000\n", "{}", err);
    let tests = format!(
        "\"\"\"The pool's wakes, in forked children.\"\"\"\n\n{}\ndef test_rounds():\n    \"\"\"Every queued task starts.\"\"\"\n    assert rounds() == -1\n\ndef test_many():\n    \"\"\"Many small tasks.\"\"\"\n    assert many() == 298000\n\ndef test_both():\n    \"\"\"Both, on one worker.\"\"\"\n    assert rounds() == -1\n    assert many() == 298000\n",
        lib
    );
    std::fs::write(dir.join("test_wakes.pat"), tests).unwrap();
    for _ in 0..3 {
        let (ok, out, err) = pat_within(&dir, &["test", "test_wakes.pat"], 120);
        assert!(ok && out.contains("3 passed, 0 failed"), "{}{}", out, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.parquet: the book's round trip (docs/book/fr/
/// dataframe.md, a CSV read with read_df, written with write_parquet,
/// read back with read_parquet) gives the same frame through the JIT
/// (`pat run` loads the shim's shared library), a Cranelift build and an
/// LLVM build (patc links the shim's archive with its system libraries);
/// the interpreter raises the IoError spec/stdlib.md promises.
#[test]
#[cfg_attr(windows, ignore = "std.parquet: not supported on Windows yet")]
fn parquet_round_trip_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_parquet_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.pat"), PARQUET).unwrap();
    let want = "[order: int, customer: str, amount: float]\n3 true\n\
                write_parquet a\\0b: file name contained an unexpected NUL byte\n\
                read_parquet a\\0b: file name contained an unexpected NUL byte\nfalse\n";
    let (ok, out, err) = pat(&dir, &["run", "p.pat"]);
    assert!(ok, "pat run: {}", err);
    assert_eq!(out, want, "pat run");
    let (ok, _, err) = pat(&dir, &["run", "--interp", "p.pat"]);
    assert!(!ok && err.contains("IoError: write_parquet needs a compiled program"), "pat run --interp: {}", err);
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["p.pat", "-o", "pbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "patc {:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("pbin")).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "patc {:?}: {}", rel, String::from_utf8_lossy(&run.stderr));
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "patc {:?}", rel);
    }
    assert!(!dir.join("sales.parquet").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

const PARQUET: &str = r#""""std.parquet: write a frame to parquet and read it back (compiled modes)."""

from std.dataframe import read_df, read_parquet, write_parquet

def main() throws IoError, ValueError:
    """CSV -> frame -> parquet -> frame, compare.

    throws IoError: a file cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv("sales.csv", [
        ["order", "customer", "amount"],
        ["1", "ada", "42.50"],
        ["2", "grace", "18.00"],
        ["3", "ada", "60.00"],
    ], ',')?
    var df = read_df("sales.csv")
    write_parquet(df, "sales.parquet")
    var back = read_parquet("sales.parquet")
    print(back.schema())
    print(back.height, back == df)
    # a name that holds a NUL is refused
    try:
        write_parquet(df, "a\0b")
    except IoError as e:
        print(e.message())
    try:
        print(read_parquet("a\0b").height)
    except IoError as e:
        print(e.message())
    print(exists("a"))
    remove("sales.csv")?
    remove("sales.parquet")?
"#;

// ----- malformed input to the std parsers -----

/// A program run in the four native modes (the interpreter, the JIT,
/// patc, patc --release) in a fresh directory holding `files`: each
/// mode's (name, success, stdout, stderr).
fn malformed_in_four_modes(tag: &str, files: &[(&str, Vec<u8>)], prog: &str) -> Vec<(&'static str, bool, String, String)> {
    let dir = std::env::temp_dir().join(format!("pat_cli_malformed_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(dir.join("p.pat"), prog).unwrap();
    let mut outs = Vec::new();
    for (mode, args) in [("interp", &["run", "--interp", "p.pat"][..]), ("jit", &["run", "p.pat"][..])] {
        let (ok, out, err) = pat(&dir, args);
        outs.push((mode, ok, out, err));
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["p.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        outs.push((
            bin,
            run.status.success(),
            String::from_utf8_lossy(&run.stdout).into_owned(),
            String::from_utf8_lossy(&run.stderr).into_owned(),
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    outs
}

/// zlib's CRC-32 of bytes (gzip's trailer).
fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// One BGZF block (a gzip member with the BC extra field) holding
/// `data` in a stored deflate block: gzip, BGZF and tabix readers all
/// take it. At most 65,280 bytes.
fn bgzf_block(data: &[u8]) -> Vec<u8> {
    assert!(data.len() <= 65280);
    let n = data.len();
    // header 18 + stored block header 5 + data + trailer 8, minus one
    let bsize = 18 + 5 + n + 8 - 1;
    let mut out = vec![31, 139, 8, 4, 0, 0, 0, 0, 0, 255, 6, 0, b'B', b'C', 2, 0];
    out.extend_from_slice(&(bsize as u16).to_le_bytes());
    out.push(1);
    out.extend_from_slice(&(n as u16).to_le_bytes());
    out.extend_from_slice(&(!(n as u16)).to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(n as u32).to_le_bytes());
    out
}

/// Bytes as BGZF: their blocks, then the end-of-file block.
fn bgzf(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in data.chunks(65280) {
        out.extend(bgzf_block(c));
    }
    out.extend(bgzf_block(&[]));
    out
}

/// Text read from outside the program is UTF-8 with each ill-formed
/// sequence replaced by U+FFFD (Python's errors="replace"), in every
/// mode: a File's reads, gz_open's, csv_reader's, a BGZF reader's; a
/// string made so slices, indexes, reverses and formats within its
/// bytes. read_file refuses such bytes; decode_utf8_lossy replaces them
/// as the readers do; line_slice refuses an offset inside a character.
#[test]
fn invalid_utf8_from_readers_is_replaced_in_every_mode() {
    let mut data = b"ok \xc3\xa9\nbad \xff\xfe end\ncut \xe2\x82\ntrail \xf0\x9f\x98\n".to_vec();
    data.extend(std::iter::repeat_n(b'x', 3000));
    data.extend(b"\xc3\n");
    let csv = b"a,\"b\xff\nc\",d\ne\xe2,f\n".to_vec();
    let files = [("bad.txt", data.clone()), ("bad.gz", bgzf(&data)), ("bad.csv", csv)];
    let prog = r#""""Invalid UTF-8 from the readers."""

from std.bgzf import bgzf_open
from std.crypto import decode_utf8_lossy, encode_utf8
from std.csv import csv_reader, csv_split

def show(s: str):
    """A line's lengths, slices and reverse.

    s: the line.
    """
    print(len(s), s.byte_len(), s[0:6], s.reversed()[0:4], f"<{s[-3:]}>", s[len(s) - 1])

def main() throws IoError:
    """Every reader.

    throws IoError: a file is missing.
    """
    var f = open("bad.txt", "r")?
    for line in f:
        show(line)
    var s = open("bad.txt", "r")?.read()?
    print(len(s), s.byte_len())
    var ls = open("bad.txt", "r")?.lines()?
    print(len(ls), ls[1])
    var r = open("bad.txt", "r")?
    print(r.read_line()?, r.read_line()?)
    var g = gz_open("bad.gz", "r")?
    for line in g:
        show(line)
    var h = gz_open("bad.gz", "r")?
    print(h.skip_line(), h.line_slice(3, 5), h.line_text())
    print(h.skip_line(), h.line_slice(0, 6), h.line_text())
    var b = bgzf_open("bad.gz")?
    for line in b:
        show(line)
    var c = csv_reader("bad.csv", ',')?
    for rec in c:
        print(rec, len(rec[0]))
    match read_file("bad.txt"):
        case Ok(t):
            print(len(t))
        case Err(e):
            print(e)
    var raw: list[uint8] = [uint8(97), uint8(0xE0), uint8(0x80), uint8(0x80), uint8(0xF0), uint8(0x9F), uint8(0x98), uint8(98), uint8(0xED), uint8(0xA0), uint8(0x80), uint8(0xC3), uint8(0xA9)]
    var t = decode_utf8_lossy(raw)
    print(t, len(t), encode_utf8(t) == encode_utf8("a����b���é"))
    h = gz_open("bad.gz", "r")?
    h.skip_line()
    print(h.line_slice(3, 4))
"#;
    let rep = "\u{FFFD}";
    let want = format!(
        "4 5 ok é é ko <k é> é\n10 14 bad {r}{r} dne  <end> d\n5 7 cut {r} {r} tu <t {r}> {r}\n7 9 trail  {r} li <l {r}> {r}\n3001 3003 xxxxxx {r}xxx <xx{r}> {r}\n",
        r = rep
    );
    let mut all = want.clone();
    all.push_str("3032 3043\n");
    all.push_str(&format!("5 bad {r}{r} end\n", r = rep));
    all.push_str("ok é ");
    all.push_str(&format!("bad {r}{r} end\n", r = rep));
    all.push_str(&want);
    all.push_str(&format!("5 é ok é\n10 bad {r}{r} bad {r}{r} end\n", r = rep));
    all.push_str(&want);
    all.push_str(&format!("[a, b{r}\nc, d] 1\n[e{r}, f] 2\n", r = rep));
    all.push_str("IoError(\"read bad.txt: not UTF-8 text (read_bytes reads its bytes)\")\n");
    all.push_str(&format!("a{r}{r}{r}{r}b{r}{r}{r}é 10 true\n", r = rep));
    for (mode, ok, out, err) in malformed_in_four_modes("utf8", &files, prog) {
        assert_eq!(out, all, "{}: {}", mode, err);
        assert!(!ok && err.contains("IndexError: line byte offset inside a UTF-8 character"), "{}: {}", mode, err);
    }
}

/// read_parquet checks every record batch against the rows the footer
/// declares before importing it: a footer whose num_rows says 1 where
/// the data holds 3 (one byte changed) is an IoError naming the
/// mismatch in the compiled modes, nothing written past the lists (the
/// interpreter has no parquet: its IoError says so).
#[test]
#[cfg_attr(windows, ignore = "std.parquet: not supported on Windows yet")]
fn parquet_footer_row_mismatch_is_an_io_error_in_every_mode() {
    let prog = r#""""read_parquet on a file whose footer declares fewer rows than its data."""

from std.dataframe import read_df, read_parquet, write_parquet

def main() throws IoError, ValueError:
    """Write three rows, make the footer say one, read it back.

    throws IoError: a file cannot be written or read.
    throws ValueError: never.
    """
    write_csv("s.csv", [["order", "customer"], ["1", "ada"], ["2", "grace"], ["3", "ada"]], ',')?
    write_parquet(read_df("s.csv"), "s.parquet")
    var b = read_bytes("s.parquet")?
    var n = len(b)
    var flen = int(b[n - 8]) + 256 * int(b[n - 7]) + 65536 * int(b[n - 6])
    # FileMetaData's num_rows (field 3, an i64: 0x16), 3 zigzagged (0x06)
    var i = n - 8 - flen
    while not (int(b[i]) == 0x16 and int(b[i + 1]) == 0x06):
        i += 1
    b[i + 1] = uint8(0x02)
    write_bytes("s.parquet", b)?
    try:
        var df = read_parquet("s.parquet")
        print("read", df.height)
    except IoError as e:
        print(e)
    remove("s.csv")?
    remove("s.parquet")?
"#;
    let want = "IoError(\"parquet: row count mismatch in s.parquet: the data holds more than the 1 rows its metadata declares\")\n";
    for (mode, ok, out, err) in malformed_in_four_modes("parquet", &[], prog) {
        if mode == "interp" {
            assert!(!ok && err.contains("IoError: write_parquet needs a compiled program"), "{}: {}", mode, err);
        } else {
            assert!(ok, "{}: {}", mode, err);
            assert_eq!(out, want, "{}", mode);
        }
    }
}

/// A tabix index (`tabix -p vcf`) of one sequence, `chr1`, whose one
/// bin (0) holds one chunk: from the data's start to `chunk_end` (a
/// virtual offset).
fn tabix_index(chunk_end: u64) -> Vec<u8> {
    let mut b = b"TBI\x01".to_vec();
    for v in [1u32, 2, 1, 2, 0, b'#' as u32, 0, 5] {
        b.extend(v.to_le_bytes());
    }
    b.extend(b"chr1\0");
    // n_bin, bin 0, n_chunk, the chunk; n_intv, one linear offset
    b.extend(1u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.extend(chunk_end.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b
}

/// The std parsers raise the error their API promises on malformed
/// input, in every mode: json_loads a ValueError on a word cut inside a
/// character; yaml_loads a ValueError on a tag whose %-escapes are not
/// UTF-8 (and `%C3%A9` decodes to é); Tabix reads a VCF line of 5 to 7
/// columns by its REF, and an index that ends early or holds an 8-byte
/// value of 2^63 or more is an IoError.
#[test]
fn malformed_json_yaml_and_tabix_raise_in_every_mode() {
    let vcf = b"#CHROM\tPOS\tID\tREF\tALT\nchr1\t10\t.\tACGT\tA\nchr1\t20\t.\tA\tC\t50\nchr1\t30\t.\tG\tT\t50\tPASS\tEND=40\n";
    let data = bgzf(vcf);
    let block = data.len() - 28;
    let end = (block as u64) << 16;
    let good = tabix_index(end);
    let mut big = good.clone();
    let k = big.len() - 12 - 1;
    big[k] = 0x80;
    let cut = good[..good.len() - 6].to_vec();
    let files = [
        ("t.vcf.gz", data.clone()),
        ("t.vcf.gz.tbi", bgzf(&good)),
        ("big.vcf.gz", data.clone()),
        ("big.vcf.gz.tbi", bgzf(&big)),
        ("cut.vcf.gz", data.clone()),
        ("cut.vcf.gz.tbi", bgzf(&cut)),
        ("names.vcf.gz", data),
        ("names.vcf.gz.tbi", bgzf(&good[..40])),
    ];
    let prog = r#""""Malformed input to json, yaml and tabix."""

from std.bgzf import tabix_open
from std.json import Json, json_dumps, json_loads
from std.yaml import yaml_loads

def main() throws IoError:
    """Each case.

    throws IoError: a file is missing.
    """
    for text in ["aaé", "tré", "nulé", "fals", "[true, falsé]"]:
        try:
            print(json_dumps(json_loads(text)))
        except ValueError as e:
            print(e)
    for text in ["!a%C3%A9 x", "!!%73tr 5", "!!s%C3%A9q [1]", "a: !x%C3 y", "!<%FF> z", "!e%A9 x"]:
        try:
            print(json_dumps(yaml_loads(text), ensure_ascii = false))
        except ValueError as e:
            print(e)
    var t = tabix_open("t.vcf.gz")?
    var lines = t.fetch("chr1", 0, 100)?
    print(t.names, lines)
    print(t.fetch("chr1", 35, 36)?)
    for name in ["big.vcf.gz", "cut.vcf.gz", "names.vcf.gz"]:
        match tabix_open(name):
            case Ok(_):
                print("opened")
            case Err(e):
                print(e)
"#;
    let want = r#"ValueError("Expecting value: line 1 column 1 (char 0)")
ValueError("Expecting value: line 1 column 1 (char 0)")
ValueError("Expecting value: line 1 column 1 (char 0)")
ValueError("Expecting value: line 1 column 1 (char 0)")
ValueError("Expecting value: line 1 column 8 (char 7)")
"x"
"5"
ValueError("expected a node of tag tag:yaml.org,2002:séq, but found a sequence: line 1 column 1")
ValueError("while scanning a tag, expected %-escapes of UTF-8 bytes (write `%C3%A9` for `é`): line 1 column 4")
ValueError("while scanning a tag, expected %-escapes of UTF-8 bytes (write `%C3%A9` for `é`): line 1 column 1")
ValueError("while scanning a tag, expected %-escapes of UTF-8 bytes (write `%C3%A9` for `é`): line 1 column 1")
[chr1] [chr1	10	.	ACGT	A, chr1	20	.	A	C	50, chr1	30	.	G	T	50	PASS	END=40]
[chr1	30	.	G	T	50	PASS	END=40]
IoError("big.vcf.gz.tbi: a corrupt index (a value at byte 61 is 2^63 or more)")
IoError("cut.vcf.gz.tbi: a truncated index (a value at byte 73 past its 75 bytes)")
IoError("names.vcf.gz.tbi: a truncated index (its names run past its 40 bytes)")
"#;
    for (mode, ok, out, err) in malformed_in_four_modes("parsers", &files, prog) {
        assert!(ok, "{}: {}", mode, err);
        assert_eq!(out, want, "{}", mode);
    }
}

/// regex() refuses a character class name that is not ASCII letters or
/// is longer than 16 bytes with a ValueError naming it, before the C
/// library reads the pattern (Apple's overflows its stack on 32 `é`),
/// in every mode; `[:` outside a bracket expression, or a bracket
/// expression holding `:`, is no class name, and a collating element
/// before one is skipped (`[.-.]`: glibc refuses a multibyte one,
/// macOS takes it).
#[test]
fn regex_class_names_are_checked_in_every_mode() {
    let prog = r#""""Character class names."""

def main():
    """Each pattern."""
    var e = "é" * 32
    for p in ["[[:" + e + ":]]", "[[:" + "a" * 17 + ":]]", "x[^[:dígit:]]", "[[:alpha:]]x", "a[:é:]", "\\[[:é:]]", "[]a[:alpha:]]+", "[[.-.][:alnum:]]"]:
        match regex(p):
            case Ok(r):
                print("ok", r.matches("x"), r.matches("é"))
            case Err(err):
                print(err)
"#;
    let e = "é".repeat(32);
    let want = format!(
        "ValueError(\"invalid regex `[[:{e}:]]`: the character class name `{e}` is not ASCII letters, at most 16 ([:alpha:], [:digit:], [:space:], ...)\")\n\
         ValueError(\"invalid regex `[[:aaaaaaaaaaaaaaaaa:]]`: the character class name `aaaaaaaaaaaaaaaaa` is not ASCII letters, at most 16 ([:alpha:], [:digit:], [:space:], ...)\")\n\
         ValueError(\"invalid regex `x[^[:dígit:]]`: the character class name `dígit` is not ASCII letters, at most 16 ([:alpha:], [:digit:], [:space:], ...)\")\n\
         ok false false\nok false false\nok false false\nok true true\n{last}\n",
        e = e,
        // (musl's TRE, Windows's regex, has no collating elements)
        last = if cfg!(windows) { "ValueError(\"invalid regex `[[.-.][:alnum:]]`: Unknown collating element\")" } else { "ok true true" }
    );
    for (mode, ok, out, err) in malformed_in_four_modes("regex_class", &[], prog) {
        assert!(ok, "{}: {}", mode, err);
        assert_eq!(out, want, "{}", mode);
    }
}

/// A NUL in a regex text is matched as part of it (REG_STARTEND): the
/// matches run past it, `^` holds at the text's start only. A NUL in a
/// pattern is a ValueError. On macOS, whose regexec matches `$` before
/// any NUL, a text with a NUL given to a pattern with `$` is a
/// ValueError panic, as it is for any pattern where the C library has no
/// REG_STARTEND; with glibc's the match is false. Every mode.
#[test]
fn regex_nul_bytes_in_every_mode() {
    let prog = r#""""NUL bytes in regex texts and patterns."""

def main():
    """Each case."""
    var nul = str(char(0))
    var t = "abc" + nul + "<script>"
    match regex("[a-z]+"):
        case Ok(r):
            print(r.find_all("x" + nul + "yz" + nul + "w"), len(r.split("1" + nul + "a2")[0]), r.matches(nul + "q"))
            print(r.replace("q" + nul + "rs", "<\\0>").byte_len(), r.groups("1" + nul + "ab"), r.find(nul + nul + "k"))
        case Err(e):
            print(e)
    match regex("^<s|^a"):
        case Ok(r):
            print(r.find_all(t))
        case Err(e):
            print(e)
    match regex("a" + nul + "b"):
        case Ok(r):
            print("compiled", r.matches("a"))
        case Err(e):
            print(e)
    match regex("^[a-z]+$"):
        case Ok(r):
            print(r.matches("abc"))
            print(r.matches(t))
        case Err(e):
            print(e)
"#;
    let mut want = String::from(
        "[x, yz, w] 2 true\n8 Some([ab]) Some(k)\n[a]\n\
         ValueError(\"invalid regex: the pattern holds a NUL byte (byte 1), and the C library reads a pattern only up to its first NUL: remove it\")\ntrue\n",
    );
    if !cfg!(target_os = "macos") {
        want.push_str("false\n");
    }
    for (mode, ok, out, err) in malformed_in_four_modes("regex_nul", &[], prog) {
        // (musl's TRE, Windows's regex, reads a text up to its first NUL)
        if cfg!(windows) {
            assert!(!ok && out.is_empty() && err.contains("ValueError: the text holds a NUL byte, which this C library's regexec cannot match past"), "{}: {}{}", mode, out, err);
            continue;
        }
        assert_eq!(out, want, "{}: {}", mode, err);
        if cfg!(target_os = "macos") {
            assert!(!ok && err.contains("ValueError: the text holds a NUL byte and the pattern a `$`"), "{}: {}", mode, err);
        } else {
            assert!(ok, "{}: {}", mode, err);
        }
    }
}

/// YAML aliases copy at most 10,000 nodes plus 100 per node of the
/// document: a "billion laughs" text (nine levels of nine aliases) is a
/// ValueError naming the limit within a second, in every mode; a
/// document's ordinary aliases and merge keys read as before.
#[test]
fn yaml_alias_copies_have_a_budget_in_every_mode() {
    let prog = r#""""YAML alias budget."""

from std.json import json_dumps
from std.time import time_ns
from std.yaml import yaml_loads

def main() throws ValueError:
    """Each case.

    throws ValueError: a text that is not YAML.
    """
    var lol = "a: &a [\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\"]\n"
    var names = "abcdefghi"
    for k in range(1, 9):
        var p = names.byte_slice(k - 1, k)
        var q = names.byte_slice(k, k + 1)
        lol = lol + q + ": &" + q + " [" + ", ".join([f"*{p}" for _ in range(9)]) + "]\n"
    print(lol.byte_len())
    var t0 = time_ns()
    try:
        print(json_dumps(yaml_loads(lol)).byte_len())
    except ValueError as e:
        print(e)
    print((time_ns() - t0) < 1000000000)
    print(json_dumps(yaml_loads("base: &b {x: 1, y: [1, 2]}\nuse: *b\nmore: {<<: *b, z: 3}\nlist: [*b, *b]\n")))
"#;
    let want = "406\nValueError(\"found aliases that copy more than 12000 nodes (10,000 plus 100 per node of the document): a document of nested aliases: line 5 column 8\")\ntrue\n\
                {\"base\": {\"x\": 1, \"y\": [1, 2]}, \"use\": {\"x\": 1, \"y\": [1, 2]}, \"more\": {\"x\": 1, \"y\": [1, 2], \"z\": 3}, \"list\": [{\"x\": 1, \"y\": [1, 2]}, {\"x\": 1, \"y\": [1, 2]}]}\n";
    for (mode, ok, out, err) in malformed_in_four_modes("yaml_alias", &[], prog) {
        assert!(ok, "{}: {}", mode, err);
        assert_eq!(out, want, "{}", mode);
    }
}

/// csv_reader carries a record's quote state from line to line: a
/// 400 KB file whose quote never closes reads as one record in under
/// 30 seconds, in every mode (the interpreter takes 0.2 to 0.6 s alone
/// on the Mac, over 5 s beside the other tests on a CI runner;
/// rescanning the record at each line took minutes); quoted line breaks, doubled quotes, blank lines
/// and CRLF read as before. The program imports csv_reader alone: its
/// module links csv_split's.
#[test]
fn csv_reader_unclosed_quote_is_linear_in_every_mode() {
    let mut big = b"x,\"".to_vec();
    for _ in 0..40000 {
        big.extend_from_slice(b"abcdefghi\n");
    }
    let files = [("big.csv", big), ("ok.csv", b"a,\"b\nc\"\"\nd\",e\n\n\"f\"\"g\",h\r\n\"i\nj".to_vec())];
    let prog = r#""""csv_reader on an unclosed quote."""

from std.csv import csv_reader
from std.time import time_ns

def main() throws IoError:
    """Each file.

    throws IoError: a file is missing.
    """
    var t0 = time_ns()
    var n = 0
    for rec in csv_reader("big.csv", ',')?:
        n += 1
        print(len(rec), rec[0], rec[1].byte_len())
    print(n, (time_ns() - t0) < 30000000000)
    var r = csv_reader("ok.csv", ',')?
    for rec in r:
        print(rec, r.line)
"#;
    let want = "2 x 400000\n1 true\n[a, b\nc\"\nd, e] 1\n[f\"g, h] 5\n[i\nj\n] 6\n";
    for (mode, ok, out, err) in malformed_in_four_modes("csv_quote", &files, prog) {
        assert!(ok, "{}: {}", mode, err);
        assert_eq!(out, want, "{}", mode);
    }
}

/// Run a program in the interpreter, the JIT and both compiled backends;
/// each must print `want`.
fn prints_in_every_mode(name: &str, src: &str, want: &str) {
    let dir = std::env::temp_dir().join(format!("pat_cli_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.pat"), src).unwrap();
    for args in [&["run", "--interp", "p.pat"][..], &["run", "p.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        assert_eq!(out, want, "{:?}", args);
    }
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["p.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", bin, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A minus sign before zero reads as the int 0 (fixed bug, found by
/// tools/fuzz_std.sh: `yaml_loads("-0")` panicked with an integer
/// overflow).
#[test]
fn yaml_minus_zero_in_every_mode() {
    let src = r#""""YAML's -0."""

from std.json import json_dumps
from std.yaml import yaml_loads

def main() throws ValueError:
    """Read signed zeros with both schemas.

    throws ValueError: a text is not YAML.
    """
    for t in ["-0", "+0", "-00", "[-0, +0]", "- -0", "-0x0"]:
        print(t, json_dumps(yaml_loads(t)), json_dumps(yaml_loads(t, true)))
"#;
    prints_in_every_mode("yaml_minus_zero", src, "-0 0 0\n+0 0 0\n-00 0 0\n[-0, +0] [0, 0] [0, 0]\n- -0 [0] [0]\n-0x0 \"-0x0\" 0\n");
}

/// std.toml reads TOML 1.0.0 and refuses what is not TOML, with the
/// same values and errors in every mode: tests/data/toml/cases.pat,
/// valid and invalid documents of each of toml-test's categories
/// (github.com/toml-lang/toml-test, whose TOML 1.0.0 set toml_loads
/// passes whole) and the nesting limit, its output
/// tests/data/toml/cases.expected.
#[test]
fn toml_cases_in_every_mode() {
    let src = include_str!("data/toml/cases.pat");
    let want = include_str!("data/toml/cases.expected");
    prints_in_every_mode("toml_cases", src, want);
}

/// std.fs's IoErrors carry the operation, the path and the system's
/// reason; `readlink` gives a link's target as stored; `glob` finds what
/// Python's `sorted(glob.glob(p))` finds (`**` not entering a link);
/// `gzip` writes Python's `gzip.compress` bytes and `gunzip` reads
/// multi-member data; `run_process` with a time limit kills the child
/// and what it started, and `wait_timeout` gives None while a child
/// runs. The same output in every mode.
#[test]
fn fs_errors_readlink_glob_gzip_timeout_in_every_mode() {
    tools();
    let want = "read g/none: No such file or directory (os error 2)\n\
read g/a: Is a directory (os error 21)\n\
open g/a: Is a directory (os error 21)\n\
open g/none/x: No such file or directory (os error 2)\n\
write g/none/x: No such file or directory (os error 2)\n\
remove g/none: No such file or directory (os error 2)\n\
mkdir g/a: File exists (os error 17)\n\
makedirs g/k.md/x: Not a directory (os error 20)\n\
rename g/none to g/n2: No such file or directory (os error 2)\n\
list g/k.md: Not a directory (os error 20)\n\
stat g/none: No such file or directory (os error 2)\n\
lstat g/none: No such file or directory (os error 2)\n\
realpath g/none: No such file or directory (os error 2)\n\
readlink g/k.md: Invalid argument (os error 22)\n\
Ok(a) Ok(socket:[1])\n\
[g/[x], g/a, g/c, g/k.md, g/la, g/odd]\n\
[g/.h]\n\
[g/a/x.txt, g/c/q.txt, g/la/x.txt]\n\
[g/[x], g/c, g/la, g/odd]\n\
[g/[x]]\n\
[g/a/, g/c/, g/la/]\n\
[g/k.md] [] [g/odd]\n\
[g/, g/[x], g/a, g/a/b, g/a/b/y.txt, g/a/x.txt, g/c, g/c/q.txt, g/k.md, g/la, g/odd]\n\
[g/a/b/y.txt, g/a/x.txt, g/c/q.txt, g/la/x.txt]\n\
1f8b08000000000000ff4b4c4a4e494d4b4f1ca5 35 true 20\n\
[104, 105, 33]\n\
gunzip: not gzip data\n\
gunzip: truncated gzip data\n\
gunzip: corrupt gzip data\n\
run sh: timed out after 0.5 s\n\
true\n\
0 200000 300000\n\
None Some(137)\n";
    if cfg!(windows) {
        // (the files' errors and the links of this program are POSIX's)
        let src = FS_GLOB_GZIP.replace("    files()\n    gz()\n", "    gz()\n");
        let of_files = want.find("1f8b0800").unwrap();
        return runs_in_every_mode("fs_glob_gzip", &src, &want[of_files..]);
    }
    runs_in_every_mode("fs_glob_gzip", FS_GLOB_GZIP, want);
}

const FS_GLOB_GZIP: &str = r#""""std.fs's errors, readlink and glob; std.gzip in memory; run_process's
time limit."""

from std.crypto import hexlify
from std.process import run_process, start_process
from std.time import perf_counter


def show[T](r: Result[T, IoError]):
    """Print an error's message.

    r: the result.
    """
    match r:
        case Ok(_):
            print("ok")
        case Err(e):
            print(e.message())


def files() throws IoError:
    """The tree glob reads, and the errors.

    throws IoError: a fixture not made.
    """
    makedirs("g/a/b")?
    makedirs("g/.h")?
    makedirs("g/c")?
    for f in ["g/a/x.txt", "g/a/b/y.txt", "g/a/.z", "g/c/q.txt", "g/k.md", "g/[x]"]:
        write_file(f, "")?
    run_process(["ln", "-sfn", "a", "g/la"])?
    run_process(["ln", "-sfn", "socket:[1]", "g/odd"])?
    show(read_file("g/none"))
    show(read_file("g/a"))
    show(open("g/a"))
    show(open("g/none/x", "w"))
    show(write_file("g/none/x", "a"))
    show(remove("g/none"))
    show(mkdir("g/a"))
    show(makedirs("g/k.md/x"))
    show(rename("g/none", "g/n2"))
    show(list_dir("g/k.md"))
    show(stat("g/none"))
    show(lstat("g/none"))
    show(realpath("g/none"))
    show(readlink("g/k.md"))
    print(readlink("g/la"), readlink("g/odd"))
    print(glob("g/*"))
    print(glob("g/.*"))
    print(glob("g/*/*.txt"))
    print(glob("g/[!ak]*"))
    print(glob("g/[[]x]"))
    print(glob("g/*/"))
    print(glob("g/k.md"), glob("g/nope"), glob("g/odd"))
    print(glob("g/**", true))
    print(glob("g/**/*.txt", true))


def gz() throws IoError:
    """gzip and gunzip.

    throws IoError: data that does not decompress.
    """
    var data: list[uint8] = []
    for i in range(1000):
        data.append(uint8(i % 7 + 97))
    var z = gzip(data)
    print(hexlify(z[0:20]), len(z), gunzip(gzip(data, 9))? == data, len(gzip([])))
    var two = gzip([uint8(104), uint8(105)])
    two.extend(gzip([uint8(33)]))
    two.append(uint8(0))
    print(gunzip(two)?)
    show(gunzip([uint8(1), uint8(2)]))
    show(gunzip(z[0:len(z) - 3]))
    var bad = z.clone()
    bad[len(bad) - 6] = bad[len(bad) - 6] ^ uint8(255)
    show(gunzip(bad))


def processes() throws IoError:
    """A time limit.

    throws IoError: a child that does not start.
    """
    var t0 = perf_counter()
    show(run_process(["sh", "-c", "sleep 30; echo never"], "", "", {}, [], 0.5))
    print(perf_counter() - t0 < 10.0)
    var big = run_process(["sh", "-c", "head -c 300000 /dev/zero | tr '\\0' e >&2; head -c 200000 /dev/zero | tr '\\0' o"], "", "", {}, [], 30.0)?
    print(big.status, len(big.out), len(big.err))
    var p = start_process(["sleep", "30"])?
    var running = p.wait_timeout(0.1)
    p.kill()
    print(running, p.wait_timeout(10.0))


def main() throws IoError:
    """Each part.

    throws IoError: a failure.
    """
    files()
    gz()
    processes()
"#;

/// std.process's `pipe()`, `pass_fds`, `fdopen` and `close_fd`: a parent
/// passes a pipe's read end to a child and writes a line to the write
/// end; the child reads the line from the descriptor number it was given
/// and finds no other descriptor open from 3 to 63 (the other pipe, the
/// write end and a file the parent holds open are not inherited); a
/// descriptor closed twice and a standard stream in pass_fds are
/// IoErrors. Each mode runs its own parent and child; the wasm target
/// refuses std.process.
#[test]
fn pass_fds_hands_a_pipe_to_a_child_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_pass_fds_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let own = |src: &str| if cfg!(windows) { here(src).replace("(os error 9)", "(os error 6)") } else { src.to_string() };
    std::fs::write(dir.join("parent.pat"), own(PASS_FDS_PARENT)).unwrap();
    std::fs::write(dir.join("child.pat"), own(PASS_FDS_CHILD)).unwrap();
    let want = "read from the descriptor given: ticket-42\nother open descriptors: []\nstatus 0\nfileno: true true 0\nclosed twice: true\nstart true: pass_fds holds 1, a standard stream\n";
    let pat_bin = env!("CARGO_BIN_EXE_pat");
    let mut runs: Vec<(String, Vec<String>)> = Vec::new();
    for mode in [&["run"][..], &["run", "--interp"][..]] {
        let mut argv: Vec<String> = vec![pat_bin.to_string()];
        argv.extend(mode.iter().map(|a| a.to_string()));
        argv.push("parent.pat".to_string());
        argv.push(pat_bin.to_string());
        argv.extend(mode.iter().map(|a| a.to_string()));
        argv.push("child.pat".to_string());
        runs.push((mode.join(" "), argv));
    }
    for (suffix, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        for name in ["parent", "child"] {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args([&format!("{}.pat", name), "-o", &format!("{}_{}", name, suffix)]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}: {}", suffix, String::from_utf8_lossy(&st.stderr));
        }
        runs.push((format!("patc {:?}", flags), vec![dir.join(format!("parent_{}", suffix)).display().to_string(), dir.join(format!("child_{}", suffix)).display().to_string()]));
    }
    for (mode, argv) in runs {
        let st = Command::new(&argv[0]).args(&argv[1..]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["parent.pat", "-o", "p.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        assert!(!st.status.success());
        assert!(err.contains("does not support std.process (child processes, pipes, descriptors)"), "{}", err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const PASS_FDS_PARENT: &str = r#""""Pass a pipe's read end to a child."""

from std.args import argv
from std.process import pipe, fdopen, close_fd, run_process


def main() throws IoError:
    """Run the child given on the command line.

    throws IoError: a pipe or the child failed.
    """
    var r, w = pipe()?
    var r2, w2 = pipe()?
    var held = open("parent.pat")?
    var out = fdopen(w, "w")?
    out.write("ticket-42\n")?
    out.close()
    var cmd = argv()
    cmd.append(str(r))
    var p = run_process(cmd, "", "", {}, [r])?
    print(p.out.trim())
    print(f"status {p.status}")
    close_fd(r)?
    var f2 = fdopen(r2)?
    print(f"fileno: {f2.fileno() == r2} {held.fileno() > 2} {stdin().fileno()}")
    f2.close()
    close_fd(w2)?
    match close_fd(r):
        case Ok(_):
            print("closed twice: false")
        case Err(e):
            print(f"closed twice: {e.message().contains("Bad file descriptor (os error 9)")}")
    match run_process(["true"], "", "", {}, [1]):
        case Ok(_):
            print("a standard stream passed")
        case Err(e):
            print(e.message())
    held.close()
"#;

const PASS_FDS_CHILD: &str = r#""""Read the line from the descriptor given, list the others open."""

from std.args import argv
from std.process import fdopen


def main() throws IoError:
    """Read it.

    throws IoError: the descriptor given cannot be read.
    """
    var given = argv()[0].parse_int().unwrap()
    var f = fdopen(given, "r")?
    print(f"read from the descriptor given: {f.read_line()?}")
    f.close()
    var others: list[int] = []
    for fd in range(3, 64):
        match fdopen(fd, "r"):
            case Ok(_):
                others.append(fd)
            case Err(e):
                if not e.message().contains("(os error 9)"):
                    others.append(fd)
    print(f"other open descriptors: {others}")
"#;

/// std.process's raw descriptors (ISSUES #55): `poll_fds` on a pipe pair
/// (an empty pipe waits out its 0.3 s timeout; at most 10 s allowed),
/// a non-blocking read that would block (None), then data, then the end;
/// ill-formed UTF-8 replaced by `read_fd` and `decode_utf8_lossy`; a
/// socketpair round trip, and EPIPE (not SIGPIPE) once the other end is
/// closed; a child's pipes through `fileno()`; `setsid` in a child (then
/// EPERM); `process_exists` on this process, a live child and a reaped
/// one; `open_fd`, `read_at`, `write_at`; a Unix socket's descriptors;
/// `exe_path` against `realpath(argv()[0])`. The same output in the four
/// modes; the wasm target refuses std.process.
#[test]
fn raw_descriptors_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_raw_fds_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut src, mut want) = (RAW_FDS.to_string(), RAW_FDS_OUT.to_string());
    if cfg!(windows) {
        for (posix, own) in [("(os error 32)", "(os error 10054)"), ("(os error 3)", "(os error 87)"), ("(os error 17)", "(os error 80)"), ("Address already in use", "(os error 10048)"), ("(os error 2)", "(os error 10061)")] {
            assert!(src.contains(posix), "{}", posix);
            src = src.replace(posix, own);
        }
        // (a socket takes one write more after the other end's close)
        src = src.replace("    match write_fd(b, \"lost\"):", "    write_fd(b, \"lost\")?\n    match write_fd(b, \"lost\"):");
        want = want.replace("setsid: leads its session true", "setsid failed: setsid: The request is not supported. (os error 50)").replace("Operation not permitted (os error 1)", "The request is not supported. (os error 50)");
    }
    std::fs::write(dir.join("fds.pat"), src).unwrap();
    let pat_bin = env!("CARGO_BIN_EXE_pat");
    let mut runs: Vec<(String, Vec<String>)> = Vec::new();
    for mode in [&["run"][..], &["run", "--interp"][..]] {
        let mut argv: Vec<String> = vec![pat_bin.to_string()];
        argv.extend(mode.iter().map(|a| a.to_string()));
        argv.push("fds.pat".to_string());
        let mut full = argv.clone();
        full.extend(argv);
        runs.push((mode.join(" "), full));
    }
    for (suffix, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["fds.pat", "-o", &format!("fds_{}", suffix)]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", suffix, String::from_utf8_lossy(&st.stderr));
        let exe = dir.join(format!("fds_{}", suffix)).with_extension(std::env::consts::EXE_EXTENSION).display().to_string();
        runs.push((format!("patc {:?}", flags), vec![exe.clone(), exe]));
    }
    for (mode, argv) in runs {
        let _ = std::fs::remove_file(dir.join("data.bin"));
        let _ = std::fs::remove_file(dir.join("s.sock"));
        let st = Command::new(&argv[0]).args(&argv[1..]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
    }
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["fds.pat", "-o", "f.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if !(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
        assert!(!st.status.success());
        assert!(err.contains("does not support std.process (child processes, pipes, descriptors) yet"), "{}", err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const RAW_FDS_OUT: &str = "poll an empty pipe: ([], []) waited true\npoll the write end: true\nread an empty pipe: None\nwrite: Some(4)\npoll: true\nread: Some(data)\nread ill-formed: true\nread at the end: true\nsocketpair: Some([255, 65])\nsocketpair back: Some(pong)\nwrite to a closed socket: true\ndecode_utf8_lossy: true\ncat ready: 1\ncat: Some(through the descriptor\n)\nsetsid: leads its session true\nsetsid again: setsid: Operation not permitted (os error 1)\nthis process exists: true\na live child exists: true\nkilled: 137\nan ended child exists: false\nsignal_process on an ended child: true\nread_at: [9, 0, 0, 0, 1, 2, 3] [2] []\ncreated twice: true\nr+: [9, 7, 0]\naccept with none waiting: None\nlistener ready: 1\nserver read: Some(hello)\nlistened twice: true\nconnect to nothing: true\nexe_path: true\n";

const RAW_FDS: &str = r#""""std.process's raw descriptors, run as a parent (the arguments: the
command that runs this program) or as its child (a last argument
`child`)."""

from std.args import argv
from std.time import perf_counter
from std.crypto import decode_utf8_lossy
from std.process import (
    pipe,
    close_fd,
    start_process,
    run_process,
    poll_fds,
    read_fd,
    read_fd_bytes,
    write_fd,
    write_fd_bytes,
    set_blocking,
    socketpair,
    open_fd,
    read_at,
    write_at,
    listen_unix_fd,
    connect_unix_fd,
    accept_fd,
    exe_path,
    getpid,
    setsid,
    signal_process,
    process_exists,
)


def child() throws IoError:
    """Leave the session, twice.

    throws IoError: never.
    """
    match setsid():
        case Ok(sid):
            print(f"setsid: leads its session {sid == getpid()}")
        case Err(e):
            print(f"setsid failed: {e.message()}")
    match setsid():
        case Ok(_):
            print("setsid again: done")
        case Err(e):
            print(f"setsid again: {e.message()}")


def pipes() throws IoError:
    """poll_fds, a read that would block, then data, then the end.

    throws IoError: a pipe failed.
    """
    var r, w = pipe()?
    var t0 = perf_counter()
    var got = poll_fds([r], [], 0.3)?
    var waited = perf_counter() - t0
    print(f"poll an empty pipe: {got} waited {waited >= 0.25 and waited < 10.0}")
    print(f"poll the write end: {poll_fds([], [w], 0.0)? == ([], [w])}")
    set_blocking(r, false)?
    print(f"read an empty pipe: {read_fd(r, 100)?}")
    print(f"write: {write_fd(w, "xdata", 1)?}")
    print(f"poll: {poll_fds([r, -1], [], 10.0)? == ([r], [])}")
    print(f"read: {read_fd(r, 100)?}")
    write_fd_bytes(w, [uint8(0x61), uint8(0xff), uint8(0x62)])?
    poll_fds([r], [], 10.0)?
    print(f"read ill-formed: {read_fd(r, 100)? == Some("a\ufffdb")}")
    close_fd(w)?
    poll_fds([r], [], 10.0)?
    print(f"read at the end: {read_fd(r, 100)? == Some("")}")
    close_fd(r)?
    var a, b = socketpair()?
    write_fd_bytes(a, [uint8(0xff), uint8(0x41)])?
    print(f"socketpair: {read_fd_bytes(b, 10)?}")
    write_fd(b, "pong")?
    print(f"socketpair back: {read_fd(a, 10)?}")
    close_fd(a)?
    match write_fd(b, "lost"):
        case Ok(n):
            print(f"write to a closed socket: {n}")
        case Err(e):
            print(f"write to a closed socket: {e.message().contains("(os error 32)")}")
    close_fd(b)?
    print(f"decode_utf8_lossy: {decode_utf8_lossy([uint8(0x61), uint8(0xc3), uint8(0x62)]) == "a\ufffdb"}")


def children(cmd: list[str]) throws IoError:
    """A child's pipes through their descriptors, setsid in a child,
    process_exists on a live and an ended child.

    cmd: the command that runs this program.
    throws IoError: a child failed.
    """
    var p = start_process(["cat"])?
    write_fd(p.stdin.fileno(), "through the descriptor\n")?
    var ready = poll_fds([p.stdout.fileno()], [], 10.0)?
    print(f"cat ready: {len(ready[0])}")
    print(f"cat: {read_fd(p.stdout.fileno(), 100)?}")
    p.wait()
    var c = cmd.clone()
    c.append("child")
    var out = run_process(c)?
    print(out.out.trim())
    print(f"this process exists: {process_exists(getpid())}")
    var s = start_process(["sleep", "30"])?
    print(f"a live child exists: {process_exists(s.pid)}")
    signal_process(s.pid, 9)?
    print(f"killed: {s.wait()}")
    print(f"an ended child exists: {process_exists(s.pid)}")
    match signal_process(s.pid, 0):
        case Ok(_):
            print("signal_process on an ended child: Ok")
        case Err(e):
            print(f"signal_process on an ended child: {e.message().contains("(os error 3)")}")


def files() throws IoError:
    """open_fd, read_at and write_at.

    throws IoError: a file failed.
    """
    var fd = open_fd("data.bin", "x", 0o600)?
    write_at(fd, [uint8(1), uint8(2), uint8(3)], 4)?
    write_at(fd, [uint8(9)], 0)?
    close_fd(fd)?
    var rd = open_fd("data.bin")?
    print(f"read_at: {read_at(rd, 0, 100)?} {read_at(rd, 5, 1)?} {read_at(rd, 7, 4)?}")
    close_fd(rd)?
    match open_fd("data.bin", "x"):
        case Ok(_):
            print("created twice")
        case Err(e):
            print(f"created twice: {e.message().contains("(os error 17)")}")
    var rw = open_fd("data.bin", "r+", 0o600, false)?
    write_at(rw, [uint8(7)], 1)?
    print(f"r+: {read_at(rw, 0, 3)?}")
    close_fd(rw)?


def sockets() throws IoError:
    """A Unix socket's descriptors: listen, accept, connect.

    throws IoError: a socket failed.
    """
    var l = listen_unix_fd("s.sock")?
    print(f"accept with none waiting: {accept_fd(l)?}")
    var c = connect_unix_fd("s.sock")?
    var ready = poll_fds([l], [], 10.0)?
    print(f"listener ready: {len(ready[0])}")
    var srv = -1
    match accept_fd(l)?:
        case Some(fd):
            srv = fd
        case None:
            print("accept: none")
    write_fd(c, "hello")?
    print(f"server read: {read_fd(srv, 100)?}")
    match listen_unix_fd("s.sock"):
        case Ok(_):
            print("listened twice")
        case Err(e):
            print(f"listened twice: {e.message().contains("Address already in use")}")
    match connect_unix_fd("none.sock"):
        case Ok(_):
            print("connected to nothing")
        case Err(e):
            print(f"connect to nothing: {e.message().contains("(os error 2)")}")
    close_fd(c)?
    close_fd(srv)?
    close_fd(l)?


def main() throws IoError:
    """Each part, or the child's.

    throws IoError: a failure.
    """
    var args = argv()
    if len(args) > 0 and args[len(args) - 1] == "child":
        child()
        return
    pipes()
    children(args)
    files()
    sockets()
    print(f"exe_path: {exe_path()? == realpath(args[0])?}")
"#;

/// std.crypto's Ed25519 on RFC 8032's test vectors (section 7.1, all
/// five): each seed gives its public key and its signature, which
/// verifies; another message or S + L in place of S does not. The same
/// in every mode (tests/data/ed25519/rfc8032.pat).
#[test]
fn ed25519_rfc8032_vectors_in_every_mode() {
    let src = include_str!("data/ed25519/rfc8032.pat");
    let mut want = String::new();
    for name in ["1", "2", "3", "1024", "SHA(abc)"] {
        want.push_str(&format!("TEST {}: public true, signature true, verifies true\n  other message false, S + L false\n", name));
    }
    prints_in_every_mode("ed25519_rfc8032", src, &want);
}

/// std.crypto's ed25519_verify on Wycheproof's 210 Ed25519 cases
/// (tests/data/ed25519/wycheproof.pat): every valid signature verifies,
/// every invalid one (S of L or more, malformed points, truncated or
/// padded signatures, bit flips) is refused; the 29 `acceptable` ones
/// (small-order and mixed-order public keys) verify, as the equation
/// without the cofactor has them. Compiled by Cranelift (the JIT and
/// patc), by LLVM, and for wasm when the WASI toolchain is installed.
/// The interpreter runs the RFC 8032 vectors (above) and the example's
/// cases: 210 verifications are half a minute there.
#[test]
fn ed25519_wycheproof_vectors_compiled_and_on_wasm() {
    let src = include_str!("data/ed25519/wycheproof.pat");
    let want = "210 cases: 117 valid verified, 64 invalid refused\nacceptable: 29 accepted, 0 refused\n";
    let dir = std::env::temp_dir().join(format!("pat_cli_wycheproof_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.pat"), src).unwrap();
    let (ok, out, err) = pat(&dir, &["run", "w.pat"]);
    assert!(ok, "jit: {}", err);
    assert_eq!(out, want, "jit");
    for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{}: {}", bin, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{}", bin);
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "w.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if !(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
            assert!(st.status.success(), "{}", err);
            let run = Command::new("wasmtime").args(["run", "w.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.crypto's ECDSA P-256 SHA-256 verification on RFC 6979's
/// appendix A.2.5 ("sample" and "test") and NIST CAVP's SigVer cases for
/// [P-256,SHA-256] (3 to pass, 12 with the message, the key, r or s
/// changed): each verifies or not as published, as r || s; those that
/// verify also as DER and with the compressed key. Then wrong lengths,
/// r or s of 0 or n, keys off the curve, of the other parity, hybrid or
/// at infinity, a coordinate of p, non-DER encodings: all refused, and
/// p256_public_key_from_xy's ValueErrors. The same in every mode
/// (tests/data/p256/vectors.pat).
#[test]
fn p256_vectors_in_every_mode() {
    let src = include_str!("data/p256/vectors.pat");
    let mut want = String::from("RFC 6979 sample P: true true true\nRFC 6979 test P: true true true\n");
    for (i, r) in "FFFPPFFFFFFFFFP".chars().enumerate() {
        if r == 'P' {
            want.push_str(&format!("CAVP {} P: true true true\n", i + 1));
        } else {
            want.push_str(&format!("CAVP {} F: false\n", i + 1));
        }
    }
    want.push_str(concat!(
        "key true true\n",
        "other message false\n",
        "r = n, r = 0, s = n, s = 0 false false false false\n",
        "short signature false long false\n",
        "infinity key false 64-byte key false\n",
        "hybrid key false\n",
        "other parity false\n",
        "off the curve false\n",
        "x = p false\n",
        "DER true trailing byte false\n",
        "long length false r || s as DER false\n",
        "p256_public_key_from_xy: the point is not on P-256\n",
        "p256_public_key_from_xy: coordinates of 31 and 32 bytes, not 32\n",
    ));
    prints_in_every_mode("p256_vectors", src, &want);
}

/// std.crypto's p256_verify_der and p256_verify on Wycheproof's ECDSA
/// P-256 SHA-256 cases (tests/data/p256/): 484 with DER signatures (174
/// valid verified; 310 invalid refused: BER and other non-DER
/// encodings, r or s out of range or replaced by r + n and the like,
/// points at infinity, edge-case arithmetic) and 262 with r || s (173
/// valid, 89 invalid); neither file has `acceptable` cases. Compiled by
/// Cranelift (the JIT and patc), by LLVM, and for wasm when the WASI
/// toolchain is installed. The interpreter runs the published vectors
/// (above): a verification takes half a second there.
#[test]
fn p256_wycheproof_vectors_compiled_and_on_wasm() {
    let files = [
        ("der", include_str!("data/p256/wycheproof_der.pat"), "484 cases: 174 valid verified, 310 invalid refused\nacceptable: 0 accepted, 0 refused\n"),
        ("p1363", include_str!("data/p256/wycheproof_p1363.pat"), "262 cases: 173 valid verified, 89 invalid refused\nacceptable: 0 accepted, 0 refused\n"),
    ];
    for (name, src, want) in files {
        let dir = std::env::temp_dir().join(format!("pat_cli_p256_wycheproof_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("w.pat"), src).unwrap();
        let (ok, out, err) = pat(&dir, &["run", "w.pat"]);
        assert!(ok, "{} jit: {}", name, err);
        assert_eq!(out, want, "{} jit", name);
        for (bin, flags) in [("dev", &[][..]), ("rel", &["--release"][..])] {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{} {}: {}", name, bin, String::from_utf8_lossy(&st.stderr));
            let run = Command::new(dir.join(bin)).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{} {}", name, bin);
        }
        if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["w.pat", "-o", "w.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&st.stderr).to_string();
            if !(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld")) {
                assert!(st.status.success(), "{}: {}", name, err);
                let run = Command::new("wasmtime").args(["run", "w.wasm"]).current_dir(&dir).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&run.stdout), want, "{} wasm", name);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A NUL byte in a line read by std.gzip is a byte of the line in every
/// mode (fixed bug, found by tools/fuzz_std.sh: the interpreter's lines
/// stopped at a NUL and lost the rest of the line, its newline included).
#[test]
fn gz_lines_keep_nul_bytes_in_every_mode() {
    let src = r#""""NUL bytes in gzip lines."""

def main() throws IoError:
    """Write a gzip file and a plain one holding NULs, read their lines.

    throws IoError: a file cannot be written or read.
    """
    var g = gz_open("nul.gz", "w")?
    g.write("a\0b\nc\n\0\n")?
    g.close()
    write_file("nul.txt", "x\0\0y\nz")?
    for path in ["nul.gz", "nul.txt"]:
        for line in gz_open(path, "r")?:
            print(path, line.byte_len(), line.replace("\0", "<0>"))
        var h = gz_open(path, "r")?
        print(h.skip_line(), h.line_text().byte_len())
    remove("nul.gz")?
    remove("nul.txt")?
"#;
    prints_in_every_mode("gz_nul", src, "nul.gz 3 a<0>b\nnul.gz 1 c\nnul.gz 1 <0>\n3 3\nnul.txt 4 x<0><0>y\nnul.txt 1 z\n4 4\n");
}

/// A dict literal that repeats a key keeps its first place and the last
/// value, as Python's (fixed bug, found by tools/fuzz_diff.sh: the
/// interpreter kept both entries).
#[test]
fn dict_literal_repeated_keys_in_every_mode() {
    let src = r#""""Repeated keys in dict literals."""

def main():
    """Build dicts whose literals repeat keys."""
    var d = {"a": 1, "b": 2, "a": 3}
    print(d, len(d), d["a"])
    var k = "k"
    var e = {k: [1], "k": [2, 3], "z": [], k: [4]}
    print(e, len(e))
"#;
    prints_in_every_mode("dict_repeat", src, "{a: 3, b: 2} 2 3\n{k: [4], z: []} 2\n");
}

/// `par_map` over a comprehension written in its call compiles (fixed
/// bug, found by tools/fuzz_diff.sh's driver: the Send check checked the
/// argument a second time and erased the type of the comprehension's
/// list, so the compiled modes failed with "unknown function `list`").
#[test]
fn par_map_over_a_comprehension_in_every_mode() {
    let src = r#""""par_map over a comprehension."""

from std.task import par_map

def sq(x: int) -> int:
    """Square.

    x: a value.
    returns: its square.
    """
    return x * x

def main():
    """Map over comprehensions."""
    var first = 3
    print(par_map([first + k for k in range(4)], lambda s: sq(s)))
    print(par_map([str(k) for k in range(3) if k != 1], lambda s: s + "!"))
"#;
    prints_in_every_mode("par_map_comprehension", src, "[9, 16, 25, 36]\n[0!, 2!]\n");
}

/// A try body that copies an enclosing name into a local (`var c = b`)
/// and reads it nowhere else captures it (fixed bug, found by
/// tools/fuzz_diff.sh: the compiled modes and the JIT failed with
/// "undefined variable `b` (in __try1)").
#[test]
fn try_bodies_copying_enclosing_names_in_every_mode() {
    let src = r#""""Plain copies of enclosing names in try bodies."""

class P:
    """A point.

    a: a value.
    """
    a: int

def gen(n: int) -> Iterator[int]:
    """Yield a copy.

    n: the value.
    returns: the values.
    """
    var m = n
    try:
        var k = m
        yield k
    except ValueError as e:
        yield 0

def main():
    """Copy names in try bodies."""
    var b = true
    var s = "hé"
    var xs = [1, 2]
    var p = P(7)
    var f = 2.5
    for i in range(2):
        try:
            var c = b
            var t = s
            var ys = xs
            var q = p
            var g = f
            try:
                var j = i
                print(c, t, ys, q.a, g, j)
            finally:
                var u = s
                print(u)
        except ValueError as e:
            print("x")
    for v in gen(4):
        print(v)
"#;
    prints_in_every_mode("try_copy", src, "true hé [1, 2] 7 2.5 0\nhé\ntrue hé [1, 2] 7 2.5 1\nhé\n4\n");
}

/// A package whose module `name.pat` holds `body` (after its imports),
/// in `dir/src`, with `deps` and more manifest text.
fn audit_pkg(dir: &Path, name: &str, deps: &str, more: &str, imports: &str, body: &str) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("pat.toml"), format!("[package]\nname = \"{}\"\nentry = \"src/{}.pat\"\n\n[dependencies]\n{}\n{}", name, name, deps, more)).unwrap();
    std::fs::write(dir.join("src").join(format!("{}.pat", name)), format!("\"\"\"{}.\"\"\"\n{}\n\n{}", name, imports, body)).unwrap();
}

/// `pat audit`: each package's capabilities with their places (a
/// process spawned, an unsafe block, an extern function), a use through
/// another dependency shown as indirect with its path, `[native]` C
/// sources reported and not built; `--deny` fails on a dependency's use
/// and names it; `--json`.
#[test]
fn audit_reports_capabilities() {
    let base = std::env::temp_dir().join(format!("pat_cli_audit_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let doc = |what: &str| format!("    \"\"\"{}.\n\n    returns: it.\n    \"\"\"\n", what);
    audit_pkg(
        &base.join("spawner"),
        "spawner",
        "",
        "",
        "import std.process as p",
        &format!("def shell(cmd: str) -> str:\n    \"\"\"Run a command.\n\n    cmd: the command.\n    returns: its output.\n    \"\"\"\n    match p.run_process([\"sh\", \"-c\", cmd]):\n        case Ok(o):\n            return o.out\n        case Err(e):\n            return \"\"\n"),
    );
    audit_pkg(&base.join("clean"), "clean", "", "", "", &format!("def one() -> int:\n{}    return 1\n", doc("One")));
    audit_pkg(
        &base.join("mid"),
        "mid",
        "spawner = { path = \"../spawner/src\" }\n",
        "",
        "from spawner.spawner import shell",
        &format!(
            "def listing() -> str:\n{}    return shell(\"ls\")\n\n\ndef raw(n: int) -> int:\n    \"\"\"Through a pointer.\n\n    n: a number.\n    returns: it.\n    \"\"\"\n    unsafe:\n        var q: ptr[int] = alloc(1)\n        q[0] = n\n        return q[0]\n",
            doc("A listing")
        ),
    );
    audit_pkg(
        &base.join("geo"),
        "geo",
        "",
        "[native]\nlib = \"geo\"\nc = [\"c/*.c\"]\ncflags = \"-DSCALE=1\"\n",
        "extern \"C\":\n    fn geo_area(w: int, h: int) -> int",
        &format!("def area() -> int:\n{}    unsafe:\n        return geo_area(6, 7)\n", doc("An area")),
    );
    std::fs::create_dir_all(base.join("geo/c")).unwrap();
    std::fs::write(base.join("geo/c/area.c"), "long long geo_area(long long w, long long h) { return w * h * SCALE; }\n").unwrap();
    let app = base.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("pat.toml"),
        "[package]\nname = \"app\"\nentry = \"main.pat\"\n\n[dependencies]\nclean = { path = \"../clean/src\" }\nmid = { path = \"../mid/src\" }\ngeo = { path = \"../geo/src\" }\n",
    )
    .unwrap();
    std::fs::write(
        app.join("main.pat"),
        "\"\"\"App.\"\"\"\nfrom clean.clean import one\nfrom mid.mid import listing\nfrom geo.geo import area\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(one(), area())\n    print(listing())\n",
    )
    .unwrap();
    let (ok, out, err) = pat(&app, &["audit"]);
    let out = with_slashes(out);
    assert!(ok, "{}{}", out, err);
    // the project first, then the dependencies by name
    let order: Vec<&str> = out.lines().filter(|l| l.ends_with("(the project)") || l.ends_with("(dependency)")).collect();
    assert_eq!(order, ["app (the project)", "clean (dependency)", "geo (dependency)", "mid (dependency)", "spawner (dependency)"], "{}", out);
    let section = |name: &str| -> String {
        let start = out.find(&format!("{} (", name)).unwrap();
        let rest = &out[start..];
        rest[..rest.find("\n\n").unwrap_or(rest.len())].to_string()
    };
    assert!(section("clean").contains("capabilities: none"), "{}", out);
    let spawner = section("spawner");
    assert!(spawner.contains("capabilities: process\n") && spawner.contains("src/spawner.pat:10:11  run_process"), "{}", spawner);
    let mid = section("mid");
    assert!(mid.contains("capabilities: process, unsafe"), "{}", mid);
    assert!(mid.contains("process (indirect):\n      src/mid.pat:9:12 calls shell -> spawner: src/spawner.pat:10:11  run_process"), "{}", mid);
    assert!(mid.contains("src/mid.pat:18:5  unsafe block"), "{}", mid);
    let geo = section("geo");
    assert!(geo.contains("capabilities: ffi, unsafe, native"), "{}", geo);
    assert!(geo.contains("extern \"C\" fn geo_area"), "{}", geo);
    assert!(geo.contains("native: C files c/area.c (library geo); not built yet"), "{}", geo);
    assert!(geo.contains("cc -O2 -fPIC -DSCALE=1 -c <file>.c"), "{}", geo);
    let top = section("app");
    assert!(top.contains("main.pat:10:11 calls listing -> mid: src/mid.pat:9:12 calls shell -> spawner: src/spawner.pat:10:11  run_process"), "{}", top);
    // nothing was built
    assert!(!base.join("geo/target").exists());
    // --deny: a dependency's use fails, naming it; the project's own are
    // not checked
    let (ok, _, err) = pat(&app, &["audit", "--deny", "process"]);
    let err = with_slashes(err);
    assert!(!ok);
    assert!(err.contains("denied: spawner uses process: src/spawner.pat:10:11  run_process"), "{}", err);
    assert!(err.contains("denied: mid uses process: src/mid.pat:9:12 calls shell -> spawner"), "{}", err);
    let (ok, _, err) = pat(&app, &["audit", "--deny", "net,gpu,env-write"]);
    assert!(ok, "{}", err);
    let (ok, _, err) = pat(&app, &["audit", "--deny", "native"]);
    assert!(!ok && err.contains("denied: geo uses native"), "{}", err);
    let (ok, _, err) = pat(&app, &["audit", "--deny", "sockets"]);
    assert!(!ok && err.contains("unknown capability `sockets`"), "{}", err);
    // --json: the same as data
    let (ok, out, err) = pat(&app, &["audit", "--json"]);
    assert!(ok, "{}", err);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let pkgs = v["packages"].as_array().unwrap();
    assert_eq!(pkgs[0]["name"], "app");
    assert_eq!(pkgs[0]["top"], true);
    let spawner = pkgs.iter().find(|p| p["name"] == "spawner").unwrap();
    assert_eq!(spawner["source"]["kind"], "path");
    assert_eq!(spawner["capabilities"][0]["capability"], "process");
    assert_eq!(spawner["capabilities"][0]["direct"][0]["what"], "run_process");
    assert_eq!(spawner["capabilities"][0]["direct"][0]["line"], 10);
    let mid = pkgs.iter().find(|p| p["name"] == "mid").unwrap();
    let via = &mid["capabilities"][0]["indirect"][0];
    assert_eq!(via["package"], "spawner");
    assert_eq!(via["via"][0]["calls"], "shell");
    assert_eq!(via["via"][0]["function"], "listing");
    let geo = pkgs.iter().find(|p| p["name"] == "geo").unwrap();
    assert_eq!(with_slashes(geo["native"]["c"][0].as_str().unwrap().to_string()), "c/area.c");
    assert_eq!(geo["native"]["built"], false);
    let _ = std::fs::remove_dir_all(&base);
}

fn audit_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("cannot run git");
    assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `pat audit` on a git dependency: its URL and locked commit, the
/// cached source checked against the commit (a file changed in the
/// cache is named); `--diff` against the lock before `pat update` shows
/// the capability the new commit gained, and only that.
#[test]
fn audit_git_dependency_and_diff() {
    let base = std::env::temp_dir().join(format!("pat_cli_audit_git_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let base = patc::paths::canonical(&base).unwrap();
    let cache = base.join("cache");
    let pat_in = |dir: &Path, args: &[&str]| -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(dir).env("XDG_CACHE_HOME", &cache).env_remove("PAT_OFFLINE").output().unwrap();
        (out.status.success(), with_slashes(String::from_utf8_lossy(&out.stdout).to_string()), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let lib = base.join("lib");
    let doc = "    \"\"\"A value.\n\n    returns: it.\n    \"\"\"\n";
    audit_pkg(&lib, "lib", "", "", "", &format!("def f() -> str:\n{}    return \"one\"\n", doc));
    audit_git(&lib, &["init", "-q"]);
    audit_git(&lib, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    audit_git(&lib, &["add", "-A"]);
    audit_git(&lib, &["commit", "-q", "-m", "one"]);
    let first = audit_git(&lib, &["rev-parse", "HEAD"]);
    let app = base.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("pat.toml"), format!("[package]\nname = \"app\"\nentry = \"main.pat\"\n\n[dependencies]\nlib = {{ git = \"{}\", branch = \"main\" }}\n", lib.display())).unwrap();
    std::fs::write(app.join("main.pat"), "\"\"\"App.\"\"\"\nfrom lib.lib import f\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f())\n").unwrap();
    // not fetched yet: audit never fetches
    let (ok, _, err) = pat_in(&app, &["audit"]);
    assert!(!ok && err.contains("pat fetch"), "{}", err);
    let (ok, _, err) = pat_in(&app, &["fetch"]);
    assert!(ok, "{}", err);
    let (ok, out, err) = pat_in(&app, &["audit"]);
    assert!(ok, "{}", err);
    assert!(out.contains(&format!("source: git {} main@{} (commit {}); the cached source matches the lock", with_slashes(lib.display().to_string()), &first[..7], first)), "{}", out);
    assert!(out.contains("lib (dependency)\n") && !out.contains("process"), "{}", out);
    // the next commit spawns a process; `pat update` takes it
    std::fs::copy(app.join("pat.lock"), base.join("old.lock")).unwrap();
    audit_pkg(&lib, "lib", "", "", "", &format!("def f() -> str:\n{}    return run_process([\"echo\", \"two\"]).unwrap().out\n", doc));
    audit_git(&lib, &["commit", "-q", "-am", "two"]);
    let (ok, _, err) = pat_in(&app, &["update"]);
    assert!(ok, "{}", err);
    let (ok, out, err) = pat_in(&app, &["audit", "--diff", base.join("old.lock").to_str().unwrap()]);
    assert!(ok, "{}", err);
    assert!(out.contains(&format!("lib: main@{} -> main@", &first[..7])), "{}", out);
    assert!(out.contains("  + process\n      src/lib.pat:9:12  run_process\n"), "{}", out);
    // the project gained it too, through lib
    assert!(out.starts_with("app (the project):\n  + process\n      main.pat:7:11 calls f -> lib: src/lib.pat:9:12  run_process"), "{}", out);
    assert!(!out.contains("  - "), "{}", out);
    let (ok, out, err) = pat_in(&app, &["audit", "--diff", base.join("old.lock").to_str().unwrap(), "--json"]);
    assert!(ok, "{}", err);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let lib_change = v["diff"].as_array().unwrap().iter().find(|c| c["name"] == "lib").unwrap().clone();
    assert_eq!(lib_change["gained"][0]["capability"], "process");
    // the same lock: nothing changed
    let (ok, out, _) = pat_in(&app, &["audit", "--diff", "pat.lock"]);
    assert!(ok && out == "no capability gained or lost\n", "{}", out);
    // a file of the cached checkout changed: the report says so
    let lock = std::fs::read_to_string(app.join("pat.lock")).unwrap();
    let second = lock.split("commit = \"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let co = std::fs::read_dir(cache.join("pat/git/src")).unwrap().next().unwrap().unwrap().path();
    let co = walk_for(&co, &format!("@{}", second)).expect("the checkout");
    std::fs::write(co.join("src/lib.pat"), std::fs::read_to_string(co.join("src/lib.pat")).unwrap().replace("two", "three")).unwrap();
    std::fs::write(co.join("src/extra.pat"), "\"\"\"Extra.\"\"\"\n").unwrap();
    let (ok, out, err) = pat_in(&app, &["audit"]);
    assert!(ok, "{}", err);
    assert!(out.contains("the cached source DIFFERS from the locked commit: M src/lib.pat, A src/extra.pat"), "{}", out);
    let _ = std::fs::remove_dir_all(&base);
}

/// The directory under `dir` whose name ends with `suffix`.
fn walk_for(dir: &Path, suffix: &str) -> Option<PathBuf> {
    if dir.file_name().map(|n| n.to_string_lossy().ends_with(suffix)).unwrap_or(false) {
        return Some(dir.to_path_buf());
    }
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.path().is_dir() {
            if let Some(found) = walk_for(&e.path(), suffix) {
                return Some(found);
            }
        }
    }
    None
}

/// Run the program `src` in every mode, in a directory of its own named
/// after `tag`: `pat check` (a pat.toml names it the entry), `pat run`,
/// `pat run --interp`, the binary patc builds and the one `patc
/// --release` builds. Each mode's name, success, standard output and
/// error (a build that fails gives its own error, and no output).
fn in_every_mode(tag: &str, src: &str) -> Vec<(&'static str, bool, String, String)> {
    let dir = std::env::temp_dir().join(format!("pat_cli_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.pat"), src).unwrap();
    std::fs::write(dir.join("pat.toml"), format!("[package]\nname = \"{}\"\nentry = \"main.pat\"\n", tag)).unwrap();
    let mut outs = Vec::new();
    for (mode, args) in [("check", &["check"][..]), ("jit", &["run", "main.pat"][..]), ("interp", &["run", "--interp", "main.pat"][..])] {
        let (ok, out, err) = pat(&dir, args);
        outs.push((mode, ok, out, err));
    }
    for (mode, flags) in [("patc", &[][..]), ("patc --release", &["--release"][..])] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", "bin"]).args(flags).current_dir(&dir).output().unwrap();
        if !st.status.success() {
            outs.push((mode, false, String::new(), String::from_utf8_lossy(&st.stderr).into_owned()));
            continue;
        }
        let run = Command::new(dir.join("bin")).current_dir(&dir).output().unwrap();
        let _ = std::fs::remove_file(dir.join("bin"));
        outs.push((mode, run.status.success(), String::from_utf8_lossy(&run.stdout).into_owned(), String::from_utf8_lossy(&run.stderr).into_owned()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    outs
}

/// Every mode accepts `src` and prints `want` (`pat check` prints
/// nothing).
fn runs_in_every_mode(tag: &str, src: &str, want: &str) {
    for (mode, ok, out, err) in in_every_mode(tag, src) {
        assert!(ok, "{}: {}", mode, err);
        if mode != "check" {
            assert_eq!(out, want, "{}: {}", mode, err);
        }
    }
}

/// A compiled program writes the report of an error that leaves `main` as
/// it comes: what the error's `message` prints on standard error is after
/// `error: `, before the text, and a `message` that panics leaves the panic
/// there. A display that panics (a list's third element's `fmt`) writes
/// nothing of the value, and a task's goes to its report.
#[test]
fn error_reports_are_written_as_they_come() {
    let src = |last: &str| {
        format!(
            r#""""Values whose own methods write and panic."""

class Bad:
    """An error.

    m: its text.
    """
    m: str

    @trait(Error)
    def message(self) -> str:
        """Its text, or a panic.

        returns: the text.
        """
        eprint("in message")
        if self.m == "":
            panic("no text")
        return self.m

class Odd:
    """A value.

    x: a number.
    """
    x: int

    @trait(Display)
    def fmt(self) -> str:
        """Its text, or a panic.

        returns: the text.
        """
        eprint("in fmt", self.x)
        if self.x == 3:
            panic("three")
        return f"<{{self.x}}>"

def show(n: int) -> int:
    """Print n values.

    n: how many.
    returns: n.
    """
    print([Odd(x + 1) for x in range(n)])
    return n

def fail(m: str) -> int throws Bad:
    """An error.

    m: its text.
    returns: nothing.
    throws Bad: always.
    """
    raise Bad(m)

def main() throws Bad:
    """The case.

    throws Bad: in two of them.
    """
    print("first", Odd(0))
    {}
"#,
            last
        )
    };
    let cases = [
        ("raise", "print(fail(\"it é %s\"))", "first <0>\n", "in fmt 0\nerror: in message\nBad: it é %s\n", false),
        ("message", "print(fail(\"\"))", "first <0>\n", "in fmt 0\nerror: in message\npanic: no text\n", false),
        ("display", "print(show(4))", "first <0>\n", "in fmt 0\nin fmt 1\nin fmt 2\nin fmt 3\npanic: three\n", false),
        ("task", "(spawn show(3)).detach()", "first <0>\n", "in fmt 0\nin fmt 1\nin fmt 2\nin fmt 3\ndetached task failed: panic: three\n", true),
    ];
    for (tag, last, out, err, ok) in cases {
        for (mode, done, o, e) in in_every_mode(&format!("report_{}", tag), &src(last)) {
            if mode == "check" {
                assert!(done, "{} {}: {}", tag, mode, e);
            } else if mode != "interp" {
                assert_eq!((done, o.as_str(), e.as_str()), (ok, out, err), "{} {}", tag, mode);
            }
        }
    }
}

/// Standard output and standard error in one stream, however a program
/// ends: what `print` writes is in order with what a C function writes
/// through the C library's standard output; `eprint`, a panic (of `main`,
/// a closure, a generator, a task) and an error come after what was
/// printed; `flush`, a read of standard input and `exit` write what is
/// buffered, and C's `_exit` loses it (Windows's writes it). A pipe nobody reads ends a compiled
/// program by SIGPIPE.
#[test]
fn output_keeps_its_order_at_every_end() {
    let head = r#""""Output and the ends of a program."""

from std.io import exit, flush, read_line

extern "C":
    fn printf(s: str) -> int32
    fn puts(s: str) -> int32
    fn _exit(code: int32)

class Noisy:
    """A value that tells its drop.

    n: a number.
    """
    n: int

    def drop(own self):
        """Tell it."""
        print("drop", self.n)

def boom(n: int) -> int:
    """A panic.

    n: a number.
    returns: nothing.
    """
    print("boom", n)
    if n > 0:
        panic(f"no {n}")
    return n

def count(n: int) -> Iterator[int]:
    """A generator that panics.

    n: a number.
    returns: 1, then nothing.
    """
    yield 1
    yield boom(n)

def fail(n: int) -> int throws ValueError:
    """An error.

    n: a number.
    returns: nothing.
    throws ValueError: always.
    """
    print("fail", n)
    raise ValueError(f"no {n}")

def main() throws ValueError:
    """The case.

    throws ValueError: in one of them.
    """
    var kept = Noisy(1)
    print("first")
"#;
    let cases: &[(&str, &str, &str, Option<i32>)] = &[
        (
            "c",
            "unsafe:\n        var a = puts(\"puts\")\n        var b = printf(\"printf \")\n    print(\"print\")\n    eprint(\"err\")\n    unsafe:\n        var c = printf(\"kept \")\n    eprint(\"err\")\n    print(\"last\")",
            "first\nputs\nprintf print\nerr\nkept err\nlast\ndrop 1\n",
            Some(0),
        ),
        ("input", "var a = read_line().unwrap()\n    print(\"got\", a)", "first\ngot \ndrop 1\n", Some(0)),
        ("exit", "eprint(\"err\")\n    print(\"last\")\n    exit(7)", "first\nerr\nlast\n", Some(7)),
        ("_exit", "flush()\n    print(\"lost\")\n    unsafe:\n        _exit(int32(3))", if cfg!(windows) { "first\nlost\n" } else { "first\n" }, Some(3)),
        ("panic", "print(boom(2))", "first\nboom 2\ndrop 1\npanic: no 2\n", Some(1)),
        ("closure", "print(sorted([5, 4], key=lambda x: boom(x)))", "first\nboom 5\ndrop 1\npanic: no 5\n", Some(1)),
        ("generator", "for x in count(3):\n        print(x)", "first\n1\nboom 3\ndrop 1\npanic: no 3\n", Some(1)),
        ("task", "print((spawn boom(4)).join())", "first\nboom 4\ndrop 1\npanic: no 4\n", Some(1)),
        ("raise", "print(fail(6))", "first\nfail 6\ndrop 1\nerror: ValueError: no 6\n", Some(1)),
    ];
    let dir = std::env::temp_dir().join(format!("pat_cli_order_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // a command's standard output and error in one file, and its exit code
    // (None: a signal); its standard input is empty
    let run = |cmd: &str, args: &[&str]| {
        let f = std::fs::File::create(dir.join("both")).unwrap();
        let st = Command::new(cmd).args(args).current_dir(&dir).stdin(std::process::Stdio::null()).stdout(f.try_clone().unwrap()).stderr(f).status().unwrap();
        (std::fs::read_to_string(dir.join("both")).unwrap(), st.code())
    };
    let bin = dir.join("bin");
    let bin = bin.to_str().unwrap();
    for (tag, last, want, code) in cases {
        std::fs::write(dir.join("t.pat"), format!("{}    {}\n", head, last)).unwrap();
        assert_eq!(run(env!("CARGO_BIN_EXE_pat"), &["run", "t.pat"]), (want.to_string(), *code), "{} jit", tag);
        // the release build of the two ends most unlike each other
        let builds = if matches!(*tag, "c" | "task") { &[&[][..], &["--release"][..]][..] } else { &[&[][..]][..] };
        for &flags in builds {
            let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "bin"]).args(flags).current_dir(&dir).output().unwrap();
            assert!(st.status.success(), "{}: {}", tag, String::from_utf8_lossy(&st.stderr));
            assert_eq!(run(bin, &[]), (want.to_string(), *code), "{} {:?}", tag, flags);
        }
    }
    // the last case's binary, its standard output a pipe closed at its end
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = Command::new(bin).current_dir(&dir).stdout(writer).stderr(std::process::Stdio::piped()).output().unwrap();
        assert_eq!((out.status.signal(), String::from_utf8_lossy(&out.stderr).as_ref()), (Some(13), ""));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The names the runtime library's functions bind (their locals and
/// loop variables), read from runtime/core and runtime/std.
fn runtime_local_names() -> std::collections::BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
    let ident = |s: &str| -> String { s.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect() };
    let mut names = std::collections::BTreeSet::new();
    for sub in ["core", "std"] {
        for e in std::fs::read_dir(root.join(sub)).unwrap().flatten() {
            if e.path().extension().map_or(true, |x| x != "pat") {
                continue;
            }
            for line in std::fs::read_to_string(e.path()).unwrap().lines() {
                if !line.starts_with(' ') {
                    continue;
                }
                let t = line.trim_start();
                if let Some(rest) = t.strip_prefix("for ") {
                    // `for a, b in ...`, `for var i in ...`
                    if let Some((targets, _)) = rest.split_once(" in ") {
                        names.extend(targets.trim_start_matches("var ").split(|c: char| !(c.is_alphanumeric() || c == '_')).map(ident));
                    }
                    continue;
                }
                let t = t.strip_prefix("var ").unwrap_or(t);
                let n = ident(t);
                let rest = t[n.len()..].trim_start();
                // `n = ...`, `n: T = ...`, not `n == ...`
                let binds = (rest.starts_with('=') && !rest.starts_with("==")) || (rest.starts_with(':') && rest.contains(" = "));
                if binds {
                    names.insert(n);
                }
            }
        }
    }
    names.retain(|n| n.chars().next().is_some_and(|c| c.is_alphabetic()) && !matches!(n.as_str(), "self" | "var" | "in"));
    names
}

/// A module-level binding named like a local of a runtime library
/// function leaves the library's functions their own locals, in every
/// mode (fixed bug: `y = 1` failed the compiled modes with "`y` is moved
/// inside a loop" at runtime/core/list.pat). The program binds a global
/// for every name the library's functions bind and brings in the std
/// modules; `pat check` and `patc --check` also see std.gpu,
/// std.parquet and std.pty, which the program cannot run in every mode.
/// A loop of the program's own that binds a module-level name again
/// passes too.
#[test]
fn globals_named_like_runtime_locals_in_every_mode() {
    let names = runtime_local_names();
    assert!(names.contains("y") && names.contains("x") && names.len() > 500, "{}", names.len());
    let imports = [
        ("args", "getopt"), ("array", "matmul"), ("bgzf", "bgzf_open"), ("crypto", "sha256"), ("csv", "csv_split"),
        ("csv", "csv_reader"), ("dataframe", "DataFrame"), ("datetime", "make_date"), ("fs", "read_file"), ("fs", "glob"),
        ("gzip", "gz_open"), ("gzip", "gunzip"), ("hash", "fnv1a64"), ("json", "json_loads"), ("math", "normal_cdf"), ("net", "connect"),
        ("plot", "Figure"), ("process", "run_process"), ("random", "pcg32"), ("re", "regex"), ("stats", "mean"),
        ("sync", "Arc"), ("table", "line_reader"), ("yaml", "yaml_loads"), ("zip", "zip_open"),
    ];
    let program = |imports: &[(&str, &str)]| {
        let mut src = String::from("\"\"\"Globals named like the runtime library's locals.\"\"\"\n\n");
        for (m, n) in imports {
            src.push_str(&format!("from std.{} import {}\n", m, n));
        }
        src.push('\n');
        for n in names.iter().filter(|n| !imports.iter().any(|(_, i)| i == n)) {
            src.push_str(&format!("{} = 1\n", n));
        }
        src.push_str("\nprint(sorted([3, 1, 2]), {\"a\": 1}, {2}, \"ab\".upper(), y, x)\n");
        src
    };
    runs_in_every_mode("runtime_locals", &program(&imports), "[1, 2, 3] {a: 1} {2} AB 1 1\n");
    let dir = std::env::temp_dir().join(format!("pat_cli_runtime_locals_check_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut all = imports.to_vec();
    all.extend([("gpu", "Device"), ("dataframe", "read_parquet"), ("pty", "start_pty")]);
    std::fs::write(dir.join("all.pat"), program(&all)).unwrap();
    let c = Command::new(env!("CARGO_BIN_EXE_patc")).args(["all.pat", "--check"]).current_dir(&dir).output().unwrap();
    assert!(c.status.success(), "{}", String::from_utf8_lossy(&c.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    // a loop's own binding hides a module-level one of the same name
    let own = "\"\"\"Own.\"\"\"\n\ny = [7]\n\ndef take(l: own list[int]) -> int:\n    \"\"\"Take.\n\n    l: the list.\n    returns: its length.\n    \"\"\"\n    return len(l)\n\ndef f() -> int:\n    \"\"\"Loop.\n\n    returns: the lengths.\n    \"\"\"\n    var t = 0\n    for i in range(3):\n        var y = [i, i]\n        t += take(y)\n    var j = 0\n    while j < 2:\n        var y = [j]\n        t += take(y)\n        j += 1\n    return t\n\nprint(f(), y)\n";
    runs_in_every_mode("loop_hides_global", own, "8 [7]\n");
}

/// tests/data/borrowing/match_arms.pat: a `match` arm whose paths all
/// end in a `return` or a `raise` moves nothing for the code after the
/// match, as an `if` branch does not — in a nested match, with a guard,
/// beside `case _`, and a move before a `break` in an arm (fixed bug:
/// "use of moved value" after the match). An arm that goes on, a guard,
/// a `break` or a `continue` still carry their move where it goes: after
/// the match, to the later arms, after the loop, to the next pass (the
/// `break` case was accepted and crashed the compiled modes).
#[test]
fn match_arms_that_leave_move_nothing_after_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/match_arms.pat")).unwrap();
    runs_in_every_mode("match_arms", &src, "3 3\n4\nnone 5\n9 8 8\n900 10 0\n12 20\none\n18\n");
    let head = "\"\"\"Rejected.\"\"\"\n\nclass Opts:\n    \"\"\"Options.\n\n    n: a number.\n    \"\"\"\n    n: int\n\ndef take(o: own Opts) -> int:\n    \"\"\"Take.\n\n    o: the options.\n    returns: n.\n    \"\"\"\n    return o.n\n\ndef f(x: Option[int], o: own Opts) -> int:\n    \"\"\"F.\n\n    x: maybe.\n    o: the options.\n    returns: a number.\n    \"\"\"\n";
    let rejected = [
        ("goes_on", "    match x:\n        case Some(v):\n            var n = take(o)\n        case None:\n            pass\n    return take(o)\n", "30:17: error: use of moved value `o`"),
        ("guard", "    match x:\n        case Some(v) if take(o) > v:\n            return 1\n        case _:\n            return take(o)\n", "29:25: error: use of moved value `o`"),
        ("break", "    for i in range(3):\n        if i == 1:\n            var n = take(o)\n            break\n    return take(o)\n", "29:17: error: use of moved value `o`"),
        ("continue", "    var t = 0\n    for i in range(3):\n        match i:\n            case 1:\n                t += take(o)\n                continue\n            case _:\n                t += i\n    return t\n", "26:5: error: `o` is moved inside a loop"),
    ];
    for (tag, body, want) in rejected {
        let src = format!("{}{}\nprint(f(Some(1), Opts(2)))\n", head, body);
        for (mode, ok, _, err) in in_every_mode(&format!("match_arms_{}", tag), &src) {
            assert!(!ok && err.contains(&format!("main.pat:{}", want)), "{} {}: {}", tag, mode, err);
        }
    }
}

/// tests/data/borrowing/drop_method.pat: only `drop(own self)` is the
/// destructor; a method named `drop` taking `var self` and a key, or
/// `self` and a number, is an ordinary method, called where the program calls it and
/// never at the end of the value's scope (fixed bug: the compiled modes
/// crashed calling `S.drop(var self, key)` as the destructor).
#[test]
fn a_drop_method_other_than_the_destructor_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/drop_method.pat")).unwrap();
    runs_in_every_mode("drop_method", &src, "made 1\nu 2\nend\ndrop 1\n");
}

/// tests/data/borrowing/async_own.pat: an `own` parameter of an `async
/// def` is dropped once, at the end of the call, in every mode (fixed
/// bugs: the interpreter never dropped it; the compiled modes released
/// it twice, the future's reference and the call's, and the await then
/// read a freed box: ``TypeError: `?` on non-Result value``). A panic
/// inside drops it before the panic's message.
#[test]
fn an_own_parameter_of_an_async_def_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/async_own.pat")).unwrap();
    let want = "drop 1\n2\ndrop 2\n-1\nlate\ndrop 3\n3\ndrop 4\n5\ndrop 5\n5\ndrop 6\ncaught ValueError(\"no 6\")\ndrop 8\ndrop 7\n[9, 9]\nnot driven\ndrop 9\n0\ndrop 11\n12\n";
    runs_in_every_mode("async_own", &src, want);
    // wasm, when the WASI toolchain is there
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_async_own_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    let panics = src.replace("if len(argv()) > 1 and argv()[1] == \"panic\":", "if true:");
    for (mode, ok, out, err) in in_every_mode("async_own_panic", &panics) {
        if mode == "check" {
            continue;
        }
        assert!(!ok && out.ends_with("12\ndrop 12\n") && err.contains("panic: boom 12"), "{}: {}{}", mode, out, err);
    }
}

/// What `eprint` writes reaches stderr at once in the interpreter, as
/// in the compiled modes and Python, after the stdout written before it:
/// a program killed while it hangs has shown both (fixed bug: the
/// interpreter kept all its output until the program ended). The
/// stdout of each mode is read from a pipe.
#[test]
fn eprint_reaches_stderr_before_a_kill_in_every_mode() {
    use std::io::{BufRead, Read};
    let dir = std::env::temp_dir().join(format!("pat_cli_eprint_kill_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k.pat"), "\"\"\"Write, then hang.\"\"\"\n\ndef main():\n    \"\"\"Hang.\"\"\"\n    print(\"out 1\")\n    eprint(\"err 1\")\n    print(\"out 2\")\n    eprint(\"err 2\")\n    var i = 0\n    while true:\n        i += 1\n").unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["k.pat", "-o", "k"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let runs: [(&str, Command); 3] = [
        ("interp", { let mut c = Command::new(env!("CARGO_BIN_EXE_pat")); c.args(["run", "--interp", "k.pat"]); c }),
        ("jit", { let mut c = Command::new(env!("CARGO_BIN_EXE_pat")); c.args(["run", "k.pat"]); c }),
        ("patc", Command::new(dir.join("k"))),
    ];
    for (mode, mut cmd) in runs {
        let mut child = cmd.current_dir(&dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let pid = child.id();
        // a watchdog: a run whose stderr never comes is killed
        let watchdog = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(120));
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        });
        let mut err = std::io::BufReader::new(child.stderr.take().unwrap());
        let mut lines = String::new();
        for _ in 0..2 {
            err.read_line(&mut lines).unwrap();
        }
        child.kill().unwrap();
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        let _ = child.wait();
        drop(watchdog);
        assert_eq!(lines, "err 1\nerr 2\n", "{}", mode);
        assert_eq!(out, "out 1\nout 2\n", "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `drop` whose only parameter is its receiver, taken as `self` or
/// `var self`, is a compile error at its `def` in every mode: it reads as
/// a destructor and would not be one (the destructor is `drop(own
/// self)`). A `drop` with further parameters is a method (above).
#[test]
fn a_receiver_only_drop_without_own_is_an_error_in_every_mode() {
    for receiver in ["self", "var self"] {
        let src = format!(
            "\"\"\"D.\"\"\"\n\nclass V:\n    \"\"\"V.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    def drop({}):\n        \"\"\"Go.\"\"\"\n        print(self.n)\n\nprint(V(1).n)\n",
            receiver
        );
        for (mode, ok, out, err) in in_every_mode("drop_receiver", &src) {
            assert!(!ok && out.is_empty(), "{} {}: accepted", receiver, mode);
            assert!(
                err.contains("main.pat:10:5: error: a destructor is `def drop(own self)`; give this method another name if it is not one"),
                "{} {}: {}",
                receiver,
                mode,
                err
            );
        }
    }
}

/// A child has each argument as it was given (spaces, quotes, backslashes
/// before a quote and at the end, empty ones, a tab, a line's end, letters
/// beyond ASCII), the program itself found at a path with a space; in every
/// mode, this program being its own child. On Windows, where the arguments
/// are one text that each program takes apart, a program of another
/// language has them too.
#[test]
fn a_childs_arguments_are_as_given_in_every_mode() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat cli arguments_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""Arguments, from a parent to a child."""

from std.process import run_process


def main() throws IoError:
    """Say the arguments, or start the command given to say them.

    throws IoError: the child does not start.
    """
    var given = argv()
    if given[0] == "say":
        for a in given[1:]:
            print([a])
        return
    var odd = [
        "plain", "", "two words", " ", "\"", "a\"b", "\"quoted\"", "back\\slash", "end\\", "two words\\", "\\\\", "a\\\"b", "a\\\\\"b c\\\\",
        "\\\\host\\share dir\\", "tab\there", "line\nend", "'single'", "é ü", "日本", "🙂", "*", "%PATH%", "^&|<>()!", "-x", "/c", "a=b;c,d", "",
    ]
    var cmd = given[1:]
    cmd.append("say")
    cmd.extend(odd.clone())
    var want = "".join([f"{[a]}\n" for a in odd])
    var got = run_process(cmd)?
    print(got.out == want, got.status, [got.err])
    if given[0] == "other":
        var all = ["args"]
        all.extend(odd.clone())
        print(run_process(all)?.out.trim_end())
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let own: Vec<std::ffi::OsString> = std::iter::once(c.get_program().to_owned()).chain(c.get_args().map(|a| a.to_owned())).collect();
        let o = c.arg(if cfg!(windows) { "other" } else { "own" }).args(own).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        let (first, rest) = out.split_once('\n').unwrap_or_default();
        assert_eq!(first, "true 0 []", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
        if cfg!(windows) {
            let want = [
                "plain", "", "two words", " ", "\"", "a\"b", "\"quoted\"", "back\\slash", "end\\", "two words\\", "\\\\", "a\\\"b", "a\\\\\"b c\\\\", "\\\\host\\share dir\\", "tab\there", "line\nend", "'single'",
                "é ü", "日本", "🙂", "*", "%PATH%", "^&|<>()!", "-x", "/c", "a=b;c,d", "",
            ];
            assert_eq!(rest, want.map(|a| format!("{:?}\n", a)).concat(), "{}", mode);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An argument of a `.bat` or `.cmd` file never runs a command, as the file
/// has it (`%1`, `%*`, `"%~1"`, given on by `call`); one that holds a `"`, a `%` or a line's end, which nothing makes
/// safe, is refused, whatever the case of the file's extension, and so with
/// a dot or a space after it. The file is found in PATH without its
/// extension.
#[cfg(windows)]
#[test]
fn a_batch_files_arguments_run_nothing_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat cli batch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in path")).unwrap();
    let batch = "@echo off\r\necho [%1]\r\necho [%*]\r\necho \"%~1\"\r\ncall :part %1\r\nexit /b 7\r\n:part\r\necho [%1]\r\n";
    std::fs::write(dir.join("in path/batch tool.bat"), batch).unwrap();
    std::fs::write(dir.join("in path/Other.CMD"), batch).unwrap();
    let src = r#""""Arguments of a batch file."""

from std.process import run_process


def main():
    """Each argument, given to each file."""
    var safe = ["plain", "two words", "", "&echo RAN", "x&echo RAN", "a|echo RAN", "^&echo RAN", "a>made.txt", "<none", "(a)", "!PATH!", "end\\", "a b\\", "a;b,c=d", "&calc.exe", "x^", "@echo"]
    for name in ["batch tool", "other", ".\\in path\\batch tool.bat", "in path/Other.cmd"]:
        for a in safe:
            match run_process([name, a, "last"]):
                case Ok(r):
                    var lines = r.out.replace("\r", "").split("\n")
                    var said = [l.replace("\"", "") for l in lines if l != ""]
                    # (a `\\` at the end is there twice, for the program that
                    # the file gives it to; `call` doubles a `^`)
                    var b = a + "\\" if a.ends_with("\\") else a
                    if r.status != 7 or said != [f"[{b}]", f"[{b} last]", b, f"[{b.replace("^", "^^")}]"]:
                        print(name, [a], r.status, [r.out], [r.err])
                case Err(e):
                    print(name, [a], e.message())
        for a in ["\"", "\"&echo RAN", "%PATH%", "%", "a\nb", "a\rb", "\" & echo RAN & \""]:
            match run_process([name, a]):
                case Ok(r):
                    print("started", name, [a], [r.out])
                case Err(e):
                    if "(os error 160)" not in e.message():
                        print(e.message())
    for name in ["in path\\batch tool.bat.", "in path\\batch tool.bat ", "in path\\batch tool.BAT. ."]:
        match run_process([name, "\"&echo RAN"]):
            case Ok(r):
                print("started", [name], [r.out])
            case Err(_):
                pass
    print("done", exists("made.txt"))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let path = std::env::join_paths(std::iter::once(dir.join("in path")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.env("PATH", &path).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "done false\n", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program is looked for in PATH's directories alone: one of that name in
/// the current directory does not start; a name with a separator is a path,
/// from the child's own directory.
#[test]
fn a_program_is_not_taken_from_the_current_directory() {
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_program_path_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|d| d.join("echo").with_extension(std::env::consts::EXE_EXTENSION)).find(|p| p.is_file()).unwrap();
    for to in ["pat-here", "sub/pat-here"] {
        std::fs::copy(&real, dir.join(to).with_extension(std::env::consts::EXE_EXTENSION)).unwrap();
    }
    let src = r#""""Where a program is found."""

from std.process import run_process

def says(name: str, cwd: str):
    """Start it.

    name: the program.
    cwd: the child's directory.
    """
    match run_process([name], cwd = cwd):
        case Ok(_):
            print("started")
        case Err(e):
            print("(os error 2)" in e.message())

def main():
    """Each name."""
    says("pat-here", "")
    says("pat-here", "sub")
    says("./pat-here", "")
    says("./pat-here", "sub")
    says("sub/pat-here", "")
    says("sub/pat-here", "sub")
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "true\ntrue\nstarted\nstarted\nstarted\ntrue\n", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A child has the handles of its three streams and no other of this
/// process's, files, pipes and sockets, when several tasks start children at
/// once too: each child counts the files, directories and pipes it has.
#[cfg(windows)]
#[test]
fn a_child_has_its_own_handles_alone_in_every_mode() {
    tools();
    let src = r#""""Handles."""

from std.process import pipe, run_process, socketpair, start_process

def count() -> str:
    """Start children, one after the other.

    returns: what they say, each answer once.
    """
    var all: set[str] = set()
    for i in range(12):
        all.add(run_process(["handles"]).unwrap().out.trim())
    return str(sorted(list(all)))

def main() throws IoError:
    """Count alone, then with files and pipes open, then together.

    throws IoError: a pipe cannot be made.
    """
    var before = count()
    var held = [open("held", "w")?, open("held", "a")?]
    var ends = [pipe()?, pipe()?, socketpair()?]
    var waits = start_process(["cat"])?
    print(before, count() == before)
    var tasks = [spawn count() for i in range(8)]
    print(all([t.join() == before for t in tasks]))
    waits.stdin.close()?
    print(waits.wait())
"#;
    for (mode, ok, out, err) in in_every_mode("handles", src) {
        assert!(ok, "{}: {}", mode, err);
        if mode != "check" {
            // (the one is its current directory)
            assert_eq!(out, "[1] true\ntrue\n0\n", "{}: {}", mode, err);
        }
    }
}

/// `listen_unix(path, mode)` and `Conn.peer_uid()` on Windows, whose sockets
/// have neither permission bits nor a peer's number: an error that says it.
#[cfg(windows)]
#[test]
fn what_windows_has_not_of_unix_sockets_in_every_mode() {
    let src = r#""""Refused."""

from std.net import connect_unix, listen_unix

async def peer(l: Listener) -> str throws IoError:
    """Ask who is there.

    l: the listener.
    returns: the answer.
    throws IoError: a socket failed.
    """
    var c = await connect_unix("s")
    var s = await l.accept()
    return f"{s.peer_uid()} {c.peer_uid()}"

def main() throws IoError:
    """Ask.

    throws IoError: a socket failed.
    """
    print(listen_unix("m", 0o600).is_err(), exists("m"))
    match listen_unix("m", 0o600):
        case Ok(_):
            print("listens")
        case Err(e):
            print(e.message())
    var l = listen_unix("s")?
    print(block_on(peer(l)))
"#;
    let no = "The request is not supported. (os error 50)";
    let want = format!("true false\nlisten m: {no}\nErr(IoError(\"peer_uid: {no}\")) Err(IoError(\"peer_uid: {no}\"))\n");
    let dir = std::env::temp_dir().join(format!("pat_cli_unix_refused_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), src).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let _ = std::fs::remove_file(dir.join("s"));
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server that nothing happens to uses no processor time: it waits for a
/// connection, for a child's output and for a time at once, compiled.
#[cfg(windows)]
#[test]
fn an_idle_server_uses_no_processor_time() {
    use std::io::{BufRead, BufReader};
    use std::os::windows::io::AsRawHandle;
    use std::process::Stdio;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessTimes(h: std::os::windows::io::RawHandle, made: *mut u64, ended: *mut u64, system: *mut u64, user: *mut u64) -> i32;
    }
    tools();
    let dir = std::env::temp_dir().join(format!("pat_cli_idle_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""An idle server."""

from std.future import gather, sleep
from std.net import listen
from std.process import poll_fds, start_process

async def serve(l: Listener) -> none throws IoError:
    """Wait for a connection.

    l: the listener.
    throws IoError: the accept failed.
    """
    await l.accept()

async def wait() -> none throws IoError:
    """Wait for a time.

    throws IoError: never.
    """
    await sleep(600.0)

def reads() -> int:
    """Wait for a child's output.

    returns: how many streams are ready.
    """
    var p = start_process(["sleep", "600"]).unwrap()
    return len(poll_fds([p.stdout.fileno()], [], 600.0).unwrap()[0])

def main() throws IoError:
    """Start, and wait.

    throws IoError: the port cannot be had.
    """
    var l = listen("127.0.0.1", 0)?
    var t = spawn reads()
    print("ready")
    flush()
    block_on(gather([serve(l), wait()]))
    print(t.join())
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let mut p = Command::new(dir.join("t")).current_dir(&dir).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    let mut from = BufReader::new(p.stdout.take().unwrap());
    from.read_line(&mut line).unwrap();
    // (hundreds of nanoseconds)
    let used = || {
        let mut t = [0u64; 4];
        let at = t.as_mut_ptr();
        assert!(unsafe { GetProcessTimes(p.as_raw_handle(), at, at.add(1), at.add(2), at.add(3)) } != 0);
        t[2] + t[3]
    };
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let before = used();
    std::thread::sleep(std::time::Duration::from_secs(5));
    let spent = used() - before;
    let alive = p.try_wait().unwrap().is_none();
    // (its child, which has the pipe of no one, ends by itself: its name is
    // this test's alone)
    let _ = Command::new("taskkill").args(["/f", "/t", "/pid", &p.id().to_string()]).output();
    p.wait().unwrap();
    assert!(line == "ready\n" && alive, "{}", line);
    assert_eq!(spent, 0, "{} ms of processor time in 5 s", spent as f64 / 1e4);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server's certificate that is out of date is refused, its issuer
/// trusted; and one whose issuer nobody trusts, with the system's own
/// certificates alone (tests/data/tls: expired.pem ended in 2021).
#[test]
fn a_bad_certificate_is_refused_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_bad_certificate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["ca.pem", "server.pem", "server.key", "expired_ca.pem", "expired.pem", "expired.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let src = r#""""Bad certificates."""

from std.net import tls_connect, tls_listen

async def serve(l: TlsListener) -> str:
    """Accept one, whose handshake fails.

    l: the listener.
    returns: nothing.
    """
    try:
        var c = await l.accept()
        await c.read(1)
    except IoError:
        pass
    return ""

async def ask(port: int, ca: str) -> str:
    """Connect.

    port: the server's.
    ca: the CA file.
    returns: what comes of it.
    """
    try:
        var c = await tls_connect("localhost", port, ca_file = ca)
        return "trusted"
    except IoError as e:
        return e.message().replace(str(port), "PORT")

def main() throws IoError:
    """Each server, each CA.

    throws IoError: a server cannot listen.
    """
    for name, ca in [("server", "ca.pem"), ("expired", "expired_ca.pem"), ("server", "expired_ca.pem"), ("server", ""), ("expired", "")]:
        var l = tls_listen("127.0.0.1", 0, f"{name}.pem", f"{name}.key")?
        print(block_on(gather([serve(l), ask(l.port(), ca)]))[1])
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let (bad, expired, unknown) = ("tls localhost:PORT: certificate verify failed:", "The certificate validity has expired", "The certificate is not correctly signed by the trusted CA");
    let want = format!("trusted\n{bad} {expired}\n{bad} {unknown}\n{bad} {unknown}\n{bad} {expired};{unknown}\n");
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.env_remove("SSL_CERT_FILE").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.http and std.net's TLS against servers in the same program
/// (tests/data/tls/https.pat: TLS servers by `tls_listen`, a plain one
/// by `listen`), the same in every mode: Content-Length, chunked and
/// read-to-the-end bodies, a redirect, a POST with a JSON body, a 404,
/// too many redirects, a wrong host name, a CA not trusted, a handshake
/// timeout, plain http_get, SSL_CERT_FILE, read_bytes. The test CA and
/// certificates (tests/data/tls) were made once, valid until 2126.
#[test]
fn https_and_tls_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_https_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["https.pat", "ca.pem", "server.pem", "server.key", "other.pem", "other.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = r#"HttpResponse(200 OK) hello cl Some(1, 2) true
200 hello chunked 13
200 hello cl true
201 POST application/json {"a": [1, 2]}
200 to the end
404 false no
IoError("http: more than 2 redirects")
IoError("tls 127.0.0.1:PORT: certificate verify failed: The certificate Common Name (CN) does not match with the expected CN")
IoError("tls localhost:OTHER: certificate verify failed: The certificate is not correctly signed by the trusted CA")
IoError("tls localhost:SILENT: handshake timed out")
plain hello
IoError("HTTP 404")
hello chunked
62 99 108
[1, 1, 2, 0]
true
"#;
    for (mode, mut c) in every_mode_commands(&dir, "https.pat") {
        let st = c.env_remove("SSL_CERT_FILE").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a redirect does with the caller's headers
/// (tests/data/tls/redirect_headers.pat): `Authorization`, `Cookie`,
/// `Proxy-Authorization` and `Host` stay with the scheme, the host and the
/// port of the first URL, and are gone for good once a redirect leaves
/// them; the others go everywhere.
#[test]
fn a_redirect_keeps_the_secrets_at_their_place() {
    let dir = std::env::temp_dir().join(format!("pat_cli_redirect_headers_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["redirect_headers.pat", "ca.pem", "server.pem", "server.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = std::fs::read_to_string(data.join("redirect_headers.txt")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "redirect_headers.pat") {
        let st = c.env_remove("SSL_CERT_FILE").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&st.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
        assert!(st.status.success(), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A real https URL through the system's CA bundle (skipped when the
/// network is not there: the connection fails before TLS).
#[test]
fn https_get_of_a_public_site() {
    let dir = std::env::temp_dir().join(format!("pat_cli_https_public_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""A public page."""


async def fetch() -> str:
    """The page, or why not.

    returns: a line.
    """
    try:
        var r = await http_request("GET", "https://example.com/")
        return f"{r.status} {r.text().contains("Example Domain")}"
    except IoError as e:
        return str(e)


def main():
    """Run."""
    print(block_on(fetch()))
"#;
    std::fs::write(dir.join("t.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "t.pat"]).current_dir(&dir).env_remove("SSL_CERT_FILE").output().unwrap();
    let out = String::from_utf8_lossy(&st.stdout).trim().to_string();
    let _ = std::fs::remove_dir_all(&dir);
    if out.starts_with("connect ") {
        eprintln!("offline, skipped: {}", out);
        return;
    }
    assert_eq!(out, "200 true", "{}", String::from_utf8_lossy(&st.stderr));
}

/// A bool converted to a number kind (tests/data/num/bool_convert.pat):
/// 0 or 1 in every mode, a zero-extension in the compiled ones (it went
/// through the runtime's boxed conversion).
#[test]
fn bool_to_number_kinds_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_bool_convert_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/num/bool_convert.pat"), dir.join("t.pat")).unwrap();
    let want = "429 10 5 334 334 500.0 334.0\n1 0 1 1.0 0.0\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A CRLF file's lines (tests/data/fs/crlf_lines.pat): `\r\n` and `\n`
/// both end a line and are removed, by File's `lines`, `read_line` and
/// iteration and by std.gzip's, in every mode; a lone `\r` is a byte of
/// the line.
#[test]
fn crlf_lines_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_crlf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fs/crlf_lines.pat"), dir.join("t.pat")).unwrap();
    std::fs::write(dir.join("crlf.txt"), "a\tb\t\r\nc\r\n\r\nlone\rcr\nunix\nlast\r").unwrap();
    assert!(Command::new("gzip").args(["-k", "crlf.txt"]).current_dir(&dir).status().unwrap().success());
    let lines = "[a\tb\t]\n[c]\n[]\n[lone<CR>cr]\n[unix]\n[last<CR>]\n";
    let joined = "a\tb\t|c||lone<CR>cr|unix|last<CR>\n";
    let want = format!("{}a\tb\t\n{}{}{}", joined, &lines[lines.find("[c]").unwrap()..], joined, lines);
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An `own` parameter is the callee's value
/// (tests/data/borrowing/own_mutate.pat): its mutating methods run (a
/// class's, a list's, std.plot's `Axes.bar`), and it may be assigned; each
/// value is dropped once, the same in every mode.
#[test]
fn own_parameter_mutated_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_own_mutate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/own_mutate.pat"), dir.join("t.pat")).unwrap();
    let want = "3\ndrop 15\ndrop 100\n100\n[7, 8, 2]\ndrawn\ndrop 3\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// NaN cells in std.dataframe (tests/data/dataframe/nan_cells.pat), as
/// pandas treats them: sum, mean, count, min and max skip them, grouped
/// or not (the sum of none is 0, the others NaN); describe leaves them
/// out; write_df writes them as empty fields, tab-separated for a .tsv
/// path, and read_df reads them back as NaN. The same in every mode.
#[test]
fn dataframe_nan_cells_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_df_nan_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dataframe/nan_cells.pat"), dir.join("t.pat")).unwrap();
    let want = "sum  mean  n  min  max\n9.0  3.0   3  1.0  5.0\n1 rows x 5 cols\n\
g  sum  mean  n  min  max\na  4.0  2.0   2  1.0  3.0\nb  0.0  nan   0  nan  nan\nc  5.0  5.0   1  5.0  5.0\n3 rows x 6 cols\n\
column  n    mean  sd   min  q1   median  q3   max\nx       3.0  3.0   2.0  1.0  2.0  3.0     4.0  5.0\n1 rows x 9 cols\n\
g\tx\na\t1.0\na\t\na\t3.0\nb\t\nb\t\nc\t5.0\n\nn\n3\n1 rows x 1 cols\n";
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.dataframe against pandas (tests/data/dataframe/verbs.pat, whose
/// expected output tools/dataframe_refs.py writes with pandas 3): sort,
/// sort_values and the head after them, the four joins, is_na, fillna,
/// `~`, median, sd and variance, over NaN, ties, empty frames, one row,
/// repeated keys and keys of one side only. The same in every mode and on
/// wasm.
#[test]
fn dataframe_verbs_as_pandas_in_every_mode() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dataframe");
    let src = std::fs::read_to_string(data.join("verbs.pat")).unwrap();
    let want = std::fs::read_to_string(data.join("verbs.expected")).unwrap();
    runs_in_every_mode("df_verbs", &src, &want);
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_df_verbs_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm: {}", String::from_utf8_lossy(&run.stderr));
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `agg` over keys that come after the rows its estimate reads
/// (tests/data/dataframe/late_keys.pat): the table of groups of each part of
/// the frame grows, and the counts of its new places start at 0. In the modes
/// that use the C kernels, one build with the address sanitizer where the C
/// compiler has it (its new memory is not zeros).
#[test]
fn dataframe_groups_that_come_late_in_every_compiled_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_df_late_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dataframe/late_keys.pat"), dir.join("t.pat")).unwrap();
    std::fs::write(dir.join("probe.c"), "int main(void) { return 0; }\n").unwrap();
    let san = Command::new(patc::codegen::host_cc()).args(["-fsanitize=address", "probe.c", "-o", "probe"]).current_dir(&dir).output().is_ok_and(|o| o.status.success())
        && Command::new(dir.join("probe")).output().is_ok_and(|o| o.status.success());
    let mut runs = vec![("jit", Command::new(env!("CARGO_BIN_EXE_pat")))];
    runs[0].1.args(["run", "t.pat"]);
    for (mode, there) in [("dev", true), ("release", true), ("sanitizer", san)] {
        if !there {
            continue;
        }
        let mut c = Command::new(env!("CARGO_BIN_EXE_patc"));
        c.args(["t.pat", "-o", mode]).current_dir(&dir);
        match mode {
            "release" => c.arg("--release"),
            "sanitizer" => c.env("PAT_CFLAGS", "-fsanitize=address -g"),
            _ => &mut c,
        };
        let st = c.output().unwrap();
        assert!(st.status.success(), "{}: {}", mode, String::from_utf8_lossy(&st.stderr));
        runs.push((mode, Command::new(dir.join(mode))));
    }
    for (mode, mut c) in runs {
        let out = c.current_dir(&dir).envs([("ASAN_OPTIONS", "detect_leaks=0"), ("MALLOC_PERTURB_", "165")]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "int 300 300\nfloat 300 300\nstr 300 300\n", "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// std.dataframe's errors (tests/data/dataframe/faults.pat): every verb
/// refuses a frame whose columns and height disagree with one ValueError
/// naming the column, `columns()` panics with its text; a join kind, sort
/// directions, a missing column and types that do not fit are
/// ValueErrors; `columns()` of a filtered and sorted frame holds its
/// rows. The same in every mode.
#[test]
fn dataframe_faults_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_df_faults_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dataframe/faults.pat"), dir.join("t.pat")).unwrap();
    let want = r#"short column: [ValueError("DataFrame: column b has 1 rows, the frame's height is 3")]
height too large: [ValueError("DataFrame: column a has 3 rows, the frame's height is 5")]
height too small: [ValueError("DataFrame: column a has 3 rows, the frame's height is 2")]
names: [ValueError("DataFrame: 2 names for 1 columns")]
kind: [ValueError("DataFrame: column a has the kind "string" (a kind is "int", "float", "str" or "bool")")]
ValueError("join: how is "inner", "left", "right" or "outer", got "cross"")
ValueError("join: no column b")
ValueError("join: the key a is int on the left and str on the right")
ValueError("sort_values: 3 keys and 2 directions: descending takes one entry per key, one for all of them, or none")
ValueError("sort_values: no column b")
ValueError("sort: no column b")
ValueError("cannot apply ~ to int")
ValueError("cannot apply fillna to int and str")
ValueError("cannot median a str column")
ValueError("cannot sd a str column")
2 [a, b]
[2, 3]
[30, 10]
0 0 [a: int, b: int, c: int]
"#;
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, err);
        assert!(!out.status.success() && err.contains("ValueError: DataFrame: column a has 3 rows, the frame's height is 5"), "{}: {}", mode, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/borrowing/spawn_own.pat: a value a `spawn` moves into its
/// task (a temporary argument, `move c`) is the task's, as an async
/// def's `own` parameter is: an `own` parameter drops it at the end of
/// the call, a borrowing one when the task's call ends, once, in every
/// mode (fixed bug: it was dropped with the spawner's scope, after the
/// join). A value the spawn only borrows stays the spawner's.
#[test]
fn spawn_moves_its_arguments_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/spawn_own.pat")).unwrap();
    let want = "take 1\ndrop 1\njoined 2\ntake 2\ndrop 2\njoined 3\nlook 3\ndrop 3\njoined 3\ndrop 4\ncaught ValueError(\"no 4\")\ndrop 5\njoined 5\nlook 6\njoined 6\nhandles go\ndrop 6\n";
    runs_in_every_mode("spawn_own", &src, want);
}

/// `p.to_bytes(n)` of a `ptr[uint8]` (tests/data/ptr/to_bytes.pat): a
/// new `list[uint8]` of the first n bytes, copied at once, which grows
/// as any list; none for n <= 0. The same in every mode and on wasm.
#[test]
fn ptr_to_bytes_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/to_bytes.pat")).unwrap();
    let want = "300 0 250 0 48\n301 7\n[5, 6, 7]\n[] []\n32558\n";
    runs_in_every_mode("to_bytes", &src, want);
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_to_bytes_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `_` is a discard, bound any number of times (spec/ownership.md §2;
/// tests/data/borrowing/discard.pat): in a block, in the blocks within, in
/// a loop, in a tuple's targets, at the module's top level, in a method,
/// an async function and a generator, of another type each time. Each value
/// is dropped once, at the end of its block, the latest first. The same in
/// every mode and on wasm.
#[test]
fn a_discard_is_bound_any_number_of_times() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/borrowing/discard.pat")).unwrap();
    let want = "make 1\nmake 4\nmake 5\nmake 7\ninner\ndrop 7\ndrop 5\nmake 8\nblock\ndrop 8\ndrop 4\ndrop 1\ntuples 11 12 1 2.5\ndrop 12\ndrop 13\ndrop 10\ndrop 11\nmake 20\ndrop 20\nmake 20\ndrop 20\nmake 30\ndrop 30\nmake 31\ndrop 31\n[1, 1, 1]\nmake 40\nmake 41\ndrop 41\nmake 42\ndrop 42\ndrop 40\n43\ntwo\n3.5\ntwo\ntwo!\nmake 50\nmake 51\ndrop 50\nreads 51\n53\ndrop 51\nmake 60\nmake 61\nmoves 60\ndrop 61\ndrop 60\nmake 70\n1\nmake 71\n2\ndrop 71\ndrop 70\nmake 80\ndrop 80\nmake 90\ndrop 90\n80 90\nend\n";
    runs_in_every_mode("discard", &src, want);
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_discard_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        assert!(!err.contains("warning"), "{}", err);
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The discards of a program's modules are apart, a function's from
/// another module's top level too; an error names `_` as it is written.
#[test]
fn discards_of_several_modules_and_their_errors() {
    let dir = std::env::temp_dir().join(format!("pat_cli_discard_modules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("one.pat"), "\"\"\"One.\"\"\"\n\n_ = \"one\"\n_ = 1\n\ndef one() -> int:\n    \"\"\"One.\n\n    returns: 1.\n    \"\"\"\n    _ = 1.5\n    _ = [2]\n    return 1\n").unwrap();
    std::fs::write(dir.join("two.pat"), "\"\"\"Two.\"\"\"\n\ndef two() -> int:\n    \"\"\"Two.\n\n    returns: 2.\n    \"\"\"\n    _ = \"x\"\n    _ = 2\n    return 2\n").unwrap();
    std::fs::write(dir.join("t.pat"), "\"\"\"Main.\"\"\"\n\nfrom one import one\nfrom two import two\n\n_ = 3\n_ = [4]\n\ndef main():\n    \"\"\"Run.\"\"\"\n    _ = one()\n    _ = \"a\"\n    print(one(), two())\n").unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "1 2\n", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    for (body, text) in [
        ("    _ = 1\n    _ = 2\n    _ += 1\n", "e.pat:7:5: error: cannot mutate immutable binding `_` (bound at line 6)"),
        ("    _ = 1\n    _ = \"a\"\n    print(_ + 1)\n", "e.pat:7:"),
        ("    var _ = 1\n    _ = \"a\"\n", "e.pat:6:9: error: type mismatch: expected int, found str"),
    ] {
        std::fs::write(dir.join("e.pat"), format!("\"\"\"E.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n{}", body)).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["--check", "e.pat"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains(text) && !err.contains("discard"), "{}: {}", body, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The REPL's `_` is its last value: an echoed one binds it, `_ = v`
/// binds it again, of any type, and a function's discards are its own.
/// The same compiled and interpreted.
#[test]
fn the_repl_binds_its_last_value_and_discards() {
    let session = "1 + 2\n_ + 1\n_ = \"b\"\n_\n_ = [5]\n_\ndef g() -> int:\n    _ = 7\n    _ = \"z\"\n    return 6\n\nx = g()\n_\n_ * 2\n";
    for args in [&["repl"][..], &["repl", "--interp"]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pat"))
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("cannot run pat");
        use std::io::Write;
        child.stdin.take().unwrap().write_all(session.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut lines: Vec<String> = text.lines().skip(1).map(|l| l.replace(">>> ", "").replace("... ", "")).collect();
        lines.retain(|l| !l.trim().is_empty());
        assert_eq!(lines, ["3", "4", "b", "[5]", "[5]", "[5, 5]"], "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    }
}

/// `a ** b` of every integer type, for the bases 0, 1, 2, the type's
/// greatest (and -1, -2, its least) and the exponents 0, 1, 2, 63, 64 and
/// the greatest: the exact value, or the overflow's panic; the operands
/// read when the program runs, literals, and a module's constants. The
/// same in every mode and on wasm.
#[test]
fn integer_powers_in_every_mode() {
    let types: [(&str, i128, i128); 8] = [
        ("int", i64::MIN as i128, i64::MAX as i128),
        ("int8", -128, 127),
        ("int16", -32768, 32767),
        ("int32", i32::MIN as i128, i32::MAX as i128),
        ("uint8", 0, 255),
        ("uint16", 0, 65535),
        ("uint32", 0, u32::MAX as i128),
        ("uint64", 0, u64::MAX as i128),
    ];
    let power = |a: i128, b: i128, lo: i128, hi: i128| -> Option<i128> {
        let r = match a {
            0 => (b == 0) as i128,
            1 => 1,
            -1 => 1 - 2 * (b % 2),
            _ if b > 64 => return None,
            _ => (0..b).try_fold(1i128, |r, _| r.checked_mul(a))?,
        };
        (lo..=hi).contains(&r).then_some(r)
    };
    let (mut fns, mut tables, mut main, mut last) = (String::new(), String::new(), String::new(), String::new());
    let (mut want, mut overflows) = (String::new(), 0);
    for (i, (t, lo, hi)) in types.iter().enumerate() {
        fns += &format!("def p{i}(a: {t}, b: {t}) -> {t}:\n    \"\"\"The power.\n\n    a: the base.\n    b: the exponent.\n    returns: it.\n    \"\"\"\n    return a ** b\n\n");
        let mut bases = vec![0, 1, 2, *hi];
        if *lo < 0 {
            bases.extend([-1, -2, *lo]);
        }
        let mut constants = Vec::new();
        let mut row = Vec::new();
        for a in bases {
            for b in [0, 1, 2, 63, 64, *hi] {
                match power(a, b, *lo, *hi) {
                    Some(r) => {
                        main += &format!("    print(p{i}({t}({a}), {t}({b})), {t}({a}) ** {t}({b}))\n");
                        want += &format!("{r} {r}\n");
                        constants.push(format!("{t}({a}) ** {t}({b})"));
                        row.push(r.to_string());
                    }
                    None => {
                        last += &format!("        if k == {overflows}:\n            print(p{i}({t}({a}), {t}({b})))\n");
                        overflows += 1;
                    }
                }
            }
        }
        tables += &format!("T{i} = [{}]\n", constants.join(", "));
        main += &format!("    print(T{i})\n");
        want += &format!("[{}]\n", row.join(", "));
    }
    let src = format!(
        "\"\"\"Powers.\"\"\"\n\n{fns}{tables}\ndef main():\n    \"\"\"The values; with a number, that overflow.\"\"\"\n    if len(argv()) > 0:\n        k = argv()[0].parse_int().unwrap()\n{last}        return\n{main}"
    );
    runs_in_every_mode("powers", &src, &want);

    let dir = std::env::temp_dir().join(format!("pat_cli_powers_overflow_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.pat"), &src).unwrap();
    for (flags, bin) in [(&[][..], "dev"), (&["--release"][..], "rel"), (&["--target", "wasm"][..], "wasm")] {
        let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", bin]).args(flags).current_dir(&dir).output().unwrap();
        if bin == "wasm" {
            if !o.status.success() || !Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
                continue;
            }
            let run = Command::new("wasmtime").args(["run", bin]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
            continue;
        }
        assert!(o.status.success(), "{}: {}", bin, String::from_utf8_lossy(&o.stderr));
        // (a process each: one in five)
        for k in (0..overflows).step_by(5) {
            let o = Command::new(dir.join(bin)).arg(k.to_string()).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr);
            assert!(!o.status.success() && o.stdout.is_empty() && err.contains("integer overflow"), "{} {}: {} {}", bin, k, String::from_utf8_lossy(&o.stdout), err);
        }
    }
    for k in (0..overflows).step_by(23) {
        for args in [&["run", "t.pat"][..], &["run", "--interp", "t.pat"]] {
            let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).arg(k.to_string()).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr);
            assert!(!o.status.success() && o.stdout.is_empty() && err.contains("integer overflow"), "{:?} {}: {} {}", args, k, String::from_utf8_lossy(&o.stdout), err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every method of a `ptr[T]` called as its signature says works in every
/// mode; with an argument more or less it is a compile error that names
/// the method, what it takes and what it got, and so is a method taken as
/// a value: `pat check` says it.
#[test]
fn the_methods_of_a_pointer_are_called_with_their_arguments() {
    let program = |body: &str| format!("\"\"\"Pointers.\"\"\"\n\nfrom std.ptr import alloc\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        var p: ptr[uint8] = alloc(8)\n{}", body);
    let calls = "        p.set_data(0, 49)\n        p.set_data(1, 50)\n        p.write_volatile(2, 51)\n        print(p.is_null(), p.addr() != 0, p.offset(1)[0], p.meta(0), p.data(1), p.read_volatile(2))\n        p.prefetch(1)\n        print(p.to_str(2), p.to_bytes(3), p.parse_float(0, 3), p.take(1))\n        p = p.resize(16)\n        print(p[2], (p.take)(0))\n        p.free()\n";
    runs_in_every_mode("ptr_calls", &program(calls), "false true 50 49 50 51\n12 [49, 50, 51] Some(123.0) 50\n51 49\n");

    let dir = std::env::temp_dir().join(format!("pat_cli_ptr_arguments_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let refused = |line: &str, text: &str| {
        std::fs::write(dir.join("t.pat"), program(&format!("        {}\n", line))).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["--check", "t.pat"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains("t.pat:9:") && err.contains(text), "{}: {}", line, err);
    };
    let methods = [
        ("is_null", ""),
        ("addr", ""),
        ("free", ""),
        ("offset", "n"),
        ("resize", "n"),
        ("to_str", "n"),
        ("to_bytes", "n"),
        ("take", "i"),
        ("prefetch", "i"),
        ("meta", "i"),
        ("data", "i"),
        ("read_volatile", "i"),
        ("parse_float", "i, j"),
        ("set_data", "i, v"),
        ("write_volatile", "i, v"),
    ];
    for (name, form) in methods {
        let takes = form.split(", ").filter(|a| !a.is_empty()).count();
        for got in (0..4).filter(|g| *g != takes) {
            let s = if takes == 1 { "" } else { "s" };
            refused(&format!("p.{}({})", name, vec!["0"; got].join(", ")), &format!("error: `{name}` takes {takes} argument{s}, got {got}: `p.{name}({form})`"));
        }
        refused(&format!("var g = p.{}", name), &format!("error: `{name}` is a method, not a value: call it, `p.{name}({form})`"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `p.read_volatile(i)` and `p.write_volatile(i, v)`
/// (tests/data/ptr/volatile.pat): every element type at its edges and at
/// its own width, negative indices, the operands once each in order, from
/// generic functions and methods; a class's own methods of these names are
/// its own. The same in every mode and on wasm.
#[test]
fn volatile_accesses_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/volatile.pat")).unwrap();
    let want = r#"-9223372036854775808 9223372036854775807 -1 0 true
1.7976931348623157e+308 -0.0 5e-324 3.0
3.4e+38 0.1 1e-45
[170, 128, 170, 170, 170, 170, 170, 170] -128 -86
[170, 128, 0, 128, 170, 170, 170, 170] -32768 -32598
[170, 128, 0, 128, 255, 255, 170, 170] 65535 43690
[170, 128, 0, 128, 0, 0, 0, 128] -2147483648 -2147450710
[255, 255, 255, 255, 0, 0, 0, 128] 4294967295 2147483648
18446744073709551615 255 255
9223372036854775807 true true true
true -1
9223372036854775807 true
41 41 42 255 9 1e-45 2.5
eval p 0
eval i 0
eval q 0
eval j 0
eval v 0
44
10
105
a c
"#;
    runs_in_every_mode("volatile", &src, want);
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_volatile_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An element with no volatile access, given by a generic function's
/// instance: the error is at the access, whatever the mode.
#[test]
fn a_volatile_access_of_another_element_is_refused_in_an_instance() {
    let dir = std::env::temp_dir().join(format!("pat_cli_volatile_instance_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (t, help) in [("bool", true), ("char", true), ("str", false), ("float16", false), ("simd[int, 2]", false)] {
        let src = format!("def first[T](p: ptr[T]) -> T:\n    \"\"\"One.\n\n    p: where.\n    returns: it.\n    \"\"\"\n    unsafe:\n        return p.read_volatile(0)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        var p: ptr[{}] = alloc(2)\n        first(p)\n", t);
        std::fs::write(dir.join("t.pat"), "\"\"\"Accesses.\"\"\"\nfrom std.ptr import alloc\n\n".to_string() + &src).unwrap();
        let (pat, patc) = (env!("CARGO_BIN_EXE_pat"), env!("CARGO_BIN_EXE_patc"));
        for (bin, mode) in [(pat, &["run", "t.pat"][..]), (pat, &["run", "--interp", "t.pat"]), (patc, &["t.pat", "-o", "t"]), (patc, &["--release", "t.pat", "-o", "t"])] {
            let o = Command::new(bin).args(mode).current_dir(&dir).output().unwrap();
            assert!(!o.status.success(), "{} {:?}", t, mode);
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            let text = format!("t.pat:11:16: error: `read_volatile` is one access of 1, 2, 4 or 8 bytes, which a `ptr[{}]` does not have", t);
            assert!(err.contains(&text) && err.contains("help: a `") == help, "{} {:?}: {}", t, mode, err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `alloc(n)` panics when its bytes overflow or there is no memory, in
/// every mode and on wasm (where a size has 32 bits); `alloc(0)` is room for
/// one value.
#[test]
fn alloc_without_memory_panics_in_every_mode() {
    let src = r#""""Room there is no memory for."""

from std.ptr import alloc

def first(n: int) -> int:
    """The first value of a room, written there.

    n: the room's values.
    returns: the value.
    """
    unsafe:
        var p: ptr[int] = alloc(n)
        p[0] = 7
        var v = p[0]
        p.free()
        return v

def main():
    """Rooms for few, then for too many."""
    print(first(0), first(3))
    var many = 1 << 58
    if len("a") == 1:
        many = MANY
    print(first(many))
"#;
    for many in ["1 << 58", "(1 << 61) + 1", "9223372036854775807"] {
        for (mode, ok, out, err) in in_every_mode("alloc_full", &src.replace("MANY", many)) {
            if mode != "check" {
                assert!(!ok && out == "7 7\n" && err.contains("RuntimeError: out of memory"), "{} {}: {}{}", mode, many, out, err);
            }
        }
    }
    if !Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_alloc_wasm_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // bytes past 32 bits, whose low 32 are few
    std::fs::write(dir.join("a.pat"), src.replace("MANY", "(1 << 29) + 1")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    if !o.status.success() {
        assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        return;
    }
    let o = Command::new("wasmtime").arg("a.wasm").current_dir(&dir).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("RuntimeError: out of memory"), "{:?}", o);
}

/// A dict, a set, a list and a sort with little memory left panic: the C
/// file of the program's package has the `calloc` of the process.
#[test]
#[cfg(target_os = "macos")]
fn containers_without_memory_panic() {
    let dir = std::env::temp_dir().join(format!("pat_cli_room_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pat.toml"), "[package]\nname = \"room\"\n\n[native]\nlib = \"room\"\nc = [\"room.c\"]\n").unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/room.c"), dir.join("room.c")).unwrap();
    for (name, body) in [
        ("dict", "var d: dict[int, int] = {}\n    for i in range(100000):\n        d[i] = i"),
        ("set", "var d: set[str] = {\"a\"}\n    for i in range(100000):\n        d.add(f\"{i}\")"),
        ("list", "var d: list[list[int]] = []\n    for i in range(100000):\n        d.append([i])"),
        ("sort", "var d = [(i * 7919) % 100003 for i in range(100000)]\n    d.sort()"),
        ("sorted", "var d = [f\"{i}\" for i in range(200)]\n    d = sorted(d, key=lambda s: -len(s))"),
    ] {
        let room = if name == "sort" || name == "sorted" { 1000 } else { 40000 };
        let src = format!("\"\"\"A container that grows.\"\"\"\n\nextern \"C\":\n    fn room_left(n: int) -> none\n\ndef main():\n    \"\"\"Grow it.\"\"\"\n    unsafe:\n        room_left({})\n    {}\n    print(len(d))\n", room, body);
        std::fs::write(dir.join(format!("{}.pat", name)), src).unwrap();
        for release in [&[][..], &["--release"]] {
            let o = Command::new(env!("CARGO_BIN_EXE_patc")).arg(dir.join(format!("{}.pat", name))).arg("-o").arg(dir.join(name)).args(release).output().unwrap();
            assert!(o.status.success(), "{}: {}", name, String::from_utf8_lossy(&o.stderr));
            let o = Command::new(dir.join(name)).output().unwrap();
            assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("RuntimeError: out of memory"), "{} {:?}: {:?}", name, release, o);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `p.free()` and `p.resize(n)` (tests/data/ptr/free_resize.pat): an
/// `own ptr` freed by hand is null for every holder and not freed again
/// at its drop; one resized owns the new room and frees it once; alloc's
/// memory resized keeps its values, box elements included. The same in
/// every mode.
#[test]
fn ptr_free_and_resize_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/free_resize.pat")).unwrap();
    let want = "0 30 20\n7\n42 false false\ntrue true\n11\nkept moved\n";
    runs_in_every_mode("free_resize", &src, want);
}

/// load_npy and map_npy on malformed and hostile .npy files
/// (tests/data/npy, written by make.py; read by hostile.pat): each an
/// IoError with the same message in every mode, checked before anything
/// is allocated — never a panic, nor an array larger than its memory.
#[test]
fn npy_hostile_files_in_every_mode() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/npy");
    let dir = std::env::temp_dir().join(format!("pat_cli_npy_hostile_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&data).unwrap().flatten() {
        std::fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    let want = std::fs::read_to_string(data.join("hostile.txt")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "hostile.pat") {
        let out = c.output().unwrap();
        assert!(out.status.success(), "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `format(x, spec)` on the specs std's fuzzer found apart (fuzz/std's
/// fmt harness): a width or a precision over 2^31 - 1 is a ValueError
/// (a huge width aborted the interpreter), a precision over Rust's
/// formatter's 65,535 is written out, and `c` formats a character as
/// Python does (aligned as a number, no sign, `#` or grouping), and an
/// unknown code is named whole, the same in every mode.
#[test]
fn format_spec_limits_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fmt_limits_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""format(x, spec) with the spec and the value from the arguments."""

from std.args import argv


def main():
    """Format an int, or a float with an f after it, by the spec."""
    var a = argv()
    var s = ""
    if a[1].ends_with("f"):
        s = format(a[1].slice(0, len(a[1]) - 1).parse_float().unwrap(), a[0])
    else:
        s = format(a[1].parse_int().unwrap(), a[0])
    print(len(s), s if len(s) < 40 else s.slice(0, 12) + "..." + s.slice(len(s) - 4, len(s)))
"#;
    std::fs::write(dir.join("f.pat"), src).unwrap();
    let cases: &[(&str, &str, &str)] = &[
        ("2147483648", "1", "panic: ValueError: width too big"),
        ("72036854775808", "1", "panic: ValueError: width too big"),
        (".2147483648f", "1.5f", "panic: ValueError: precision too big"),
        ("99999999999999999999", "1", "panic: ValueError: Too many decimal digits in format string"),
        (".70000f", "0.5f", "70002 0.5000000000...0000"),
        (".70000%", "0.5f", "70004 50.000000000...000%"),
        (".70000e", "0.1f", "70006 1.0000000000...e-01"),
        (".70000g", "0.1f", "57 0.1000000000...5625"),
        ("05c", "65", "5 0000A"),
        ("5c", "233", "5     é"),
        ("^5c", "65", "5   A  "),
        ("+c", "65", "panic: ValueError: Sign not allowed with integer format specifier 'c'"),
        ("#c", "65", "panic: ValueError: Alternate form (#) not allowed with integer format specifier 'c'"),
        (",c", "65", "panic: ValueError: Cannot specify ',' with 'c'."),
        ("c", "-4294967231", "panic: ValueError: %c arg not in range(0x110000)"),
        ("c", "55296", "panic: ValueError: %c arg not in range(0x110000)"),
        ("é", "1", "panic: ValueError: Unknown format code 'é'"),
    ];
    for (mode, c) in every_mode_commands(&dir, "f.pat") {
        for (spec, value, want) in cases {
            let out = Command::new(c.get_program()).args(c.get_args()).args([spec, value]).current_dir(&dir).output().unwrap();
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert_eq!(text.lines().last().unwrap_or(""), *want, "{} {} {}", mode, spec, value);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// STARTTLS (tests/data/tls/starttls.pat): a connection greeted in
/// clear by a local server (tests/data/tls/starttls_server.py, Python's
/// ssl on the server side) is switched to TLS on its own socket by
/// `tls_upgrade`, then carries a line both ways; a wrong host name fails
/// the certificate's check. Every mode std.net's TLS supports. Skipped
/// without python3.
#[test]
fn tls_upgrade_starttls_in_every_mode() {
    use std::io::BufRead;
    if !Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_starttls_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["starttls.pat", "starttls_server.py", "ca.pem", "server.pem", "server.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = "220 ready\n220 go ahead\nHELLO OVER TLS\n220 ready\n220 go ahead\nIoError(\"tls wrong.example: certificate verify failed: The certificate Common Name (CN) does not match with the expected CN\")\n";
    for (mode, mut c) in every_mode_commands(&dir, "starttls.pat") {
        let mut server = Command::new("python3")
            .args(["-I", "starttls_server.py", "2"])
            .current_dir(&dir)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        std::io::BufReader::new(server.stdout.take().unwrap()).read_line(&mut port).unwrap();
        let out = c.arg(port.trim()).output().unwrap();
        let _ = server.kill();
        let _ = server.wait();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A TLS listener with a silent client (tests/data/tls/silent_accept.pat):
/// accept completes without the handshake, which the connection's first
/// read runs within its timeout in its own future; the next client is
/// served meanwhile (fixed bug: accept ran the handshake, and the silent
/// client held every later accept). Every mode std.net's TLS supports.
#[test]
fn tls_accept_silent_client_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_silent_accept_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["silent_accept.pat", "ca.pem", "server.pem", "server.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = "HELLO\n[IoError(\"tls accept: handshake timed out\"), served hello]\n";
    for (mode, mut c) in every_mode_commands(&dir, "silent_accept.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `peer_addr()` and `local_addr()` of both ends of a TCP connection and
/// of a TLS one (tests/data/tls/addrs.pat): each side's peer is the
/// other's local address. Every mode std.net's TLS supports.
#[test]
fn socket_addresses_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_addrs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["addrs.pat", "ca.pem", "server.pem", "server.key"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let want = "client peer 127.0.0.1 PORT\nclient local 127.0.0.1 other\nserver peer 127.0.0.1 other\nserver local 127.0.0.1 PORT\nsame port true\nhi\ntls client peer 127.0.0.1 PORT\ntls server local 127.0.0.1 PORT\ntls same port true\n";
    for (mode, mut c) in every_mode_commands(&dir, "addrs.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `http_request(..., to_file = ...)` (tests/data/tls/download.pat,
/// against tests/data/tls/download_server.py): bodies framed by
/// Content-Length and chunked written to the file with `body` empty, a
/// followed redirect's target, a redirect returned as the response, a
/// 404, a file that cannot be created and a name that holds a NUL. Every mode std.http
/// supports. Skipped without python3.
#[test]
fn http_download_to_file_in_every_mode() {
    use std::io::BufRead;
    if !Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_download_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    for f in ["download.pat", "download_server.py"] {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let mut server = Command::new("python3")
        .args(["-I", "download_server.py"])
        .current_dir(&dir)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    std::io::BufReader::new(server.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let want = "/big/3000000 200 0 3000000 0 [45, 46, 47]\n/chunked/3000000 200 0 3000000 0 [45, 46, 47]\n/redir 200 0 1000 0 [244, 245, 246]\n/redir 302 0 5 109 [118, 101, 100]\n/missing 404 0 2 110 []\nIoError(\"http: no/such/dir/out.bin: No such file or directory (os error 2)\")\nhttp: a\\0b: file name contained an unexpected NUL byte\nfalse\n";
    // (Windows tells a missing directory from a missing file)
    let want = if cfg!(windows) { want.replace("No such file or directory (os error 2)", "The system cannot find the path specified. (os error 3)") } else { want.to_string() };
    let mut failed = None;
    for (mode, mut c) in every_mode_commands(&dir, "download.pat") {
        let out = c.arg(port.trim()).output().unwrap();
        let got = String::from_utf8_lossy(&out.stdout).to_string();
        if got != want {
            failed = Some(format!("{}: {}\n{}", mode, got, String::from_utf8_lossy(&out.stderr)));
            break;
        }
    }
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(f) = failed {
        panic!("{}", f);
    }
}

/// `embed_str("path")` and `embed_bytes("path")`: the file read when the
/// program is compiled, its path relative to the calling source file's
/// directory (a module's own included), run from another directory; a
/// user's function of the name keeps its own; a missing file, a path
/// that is not a literal, bytes that are not UTF-8 and a file outside
/// the program's directory (its pat.toml's, else its entry's: `..`, an
/// absolute path, a link out) are compile errors. Every mode, and wasm.
#[test]
fn embed_files_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_embed_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app/lib")).unwrap();
    std::fs::write(dir.join("app/greeting.txt"), "héllo\nworld\n").unwrap();
    let mut blob: Vec<u8> = (0..=255u8).collect();
    blob.extend([0u8, 255]);
    std::fs::write(dir.join("app/blob.bin"), &blob).unwrap();
    std::fs::write(dir.join("app/lib/note.txt"), "from lib\n").unwrap();
    std::fs::write(dir.join("outside.txt"), "outside\n").unwrap();
    link("../outside.txt", &dir.join("app/link.txt"));
    std::fs::write(
        dir.join("app/lib/helper.pat"),
        "\"\"\"A module embedding its own file.\"\"\"\n\ndef note() -> str:\n    \"\"\"The note.\n\n    returns: its text.\n    \"\"\"\n    return embed_str(\"note.txt\") + embed_str(\"../lib/../lib/note.txt\")\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app/e.pat"),
        r#""""Files embedded when the program is compiled."""

from lib.helper import note

var LOGO: list[uint8] = embed_bytes("blob.bin")

def main():
    """Print what was embedded."""
    var text = embed_str("greeting.txt")
    print(text.trim(), len(text))
    print(len(LOGO), LOGO[0], LOGO[127], LOGO[255], LOGO[256], LOGO[257])
    print(note().trim())
"#,
    )
    .unwrap();
    let want = "héllo\nworld 12\n258 0 127 255 0 255\nfrom lib\nfrom lib\n";
    for (mode, mut c) in every_mode_commands(&dir, "app/e.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["app/e.pat", "-o", "e.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "e.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        }
    }
    // a user's own function of the name
    std::fs::write(
        dir.join("app/own.pat"),
        "\"\"\"Own.\"\"\"\n\ndef embed_str(p: str) -> str:\n    \"\"\"Mine.\n\n    p: a path.\n    returns: it.\n    \"\"\"\n    return \"mine \" + p\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(embed_str(\"x\"))\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "app/own.pat"]).current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "mine x\n");
    for (call, err) in [
        ("embed_str(\"missing.txt\")", "`embed_str`: cannot read"),
        ("embed_str(\"blob\" + \".bin\")", "`embed_str` takes one string literal"),
        ("embed_str(\"blob.bin\")", "is not UTF-8 text (`embed_bytes` takes any bytes)"),
        // the program's own files only: none outside its directory
        ("embed_str(\"../outside.txt\")", "is outside"),
        ("embed_str(\"lib/../../outside.txt\")", "is outside"),
        ("embed_str(\"link.txt\")", "is outside"),
    ] {
        std::fs::write(dir.join("app/bad.pat"), format!("\"\"\"Bad.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print({})\n", call)).unwrap();
        for interp in [false, true] {
            let mut c = Command::new(env!("CARGO_BIN_EXE_pat"));
            c.arg("run");
            if interp {
                c.arg("--interp");
            }
            let out = c.arg("app/bad.pat").current_dir(&dir).output().unwrap();
            assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains(err), "{}: {}", call, String::from_utf8_lossy(&out.stderr));
        }
    }
    // an absolute path outside, by patc
    std::fs::write(dir.join("app/bad.pat"), format!("\"\"\"Bad.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(embed_str({:?}))\n", dir.join("outside.txt").display())).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_patc")).args(["app/bad.pat", "--check"]).current_dir(&dir).output().unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("is outside"), "{}", String::from_utf8_lossy(&out.stderr));
    // within a project, its directory's files: the pat.toml's
    std::fs::write(dir.join("pat.toml"), "[package]\nname = \"embedder\"\nentry = \"app/up.pat\"\n").unwrap();
    std::fs::write(dir.join("app/up.pat"), "\"\"\"Up.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(embed_str(\"../outside.txt\").trim())\n").unwrap();
    for interp in [false, true] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat"));
        c.arg("run");
        if interp {
            c.arg("--interp");
        }
        let out = c.arg("app/up.pat").current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "outside\n", "{}", String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Programs the compiler refuses in every mode, with an error and no
/// crash: a keyword argument given twice (Python's "keyword argument
/// repeated"), a call of a type without a constructor (`Iterable[int](xs)`),
/// a generic class whose field leads back to it at a larger type argument,
/// and a generic function that calls itself at a larger one (each would
/// need instances without end).
#[test]
fn refused_programs_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_refused_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let head = "\"\"\"Refused.\"\"\"\n\n";
    let cases = [
        (
            "def f(a: int, b: int) -> int:\n    \"\"\"Sum.\n\n    a: one.\n    b: two.\n    returns: the sum.\n    \"\"\"\n    return a + b\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(a = 1, a = 2, b = 3))\n",
            "keyword argument repeated: `a`",
        ),
        ("def main():\n    \"\"\"Run.\"\"\"\n    xs = [1, 2]\n    it = Iterable[int](xs)\n    print(1)\n", "undefined name `Iterable`"),
        (
            "class Foo[T]:\n    \"\"\"A growing class.\n\n    x: its field.\n    \"\"\"\n    x: list[Foo[list[T]]]\n\ndef main():\n    \"\"\"Run.\"\"\"\n    v = Foo[int]([])\n    print(type_desc(v))\n",
            "would need instances at ever larger types",
        ),
        (
            "def f[T](x: own T, n: int) -> int:\n    \"\"\"Nest.\n\n    x: a value.\n    n: the depth.\n    returns: n.\n    \"\"\"\n    if n == 0:\n        return 0\n    return f([move x], n - 1) + 1\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(1, 3))\n",
            "is asked for at ever larger type arguments",
        ),
    ];
    for (body, want) in cases {
        std::fs::write(dir.join("r.pat"), format!("{}{}", head, body)).unwrap();
        for args in [&["run", "r.pat"][..], &["run", "--interp", "r.pat"][..]] {
            let out = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && err.contains(want) && !err.contains("panicked") && !err.contains("overflow"), "{:?} {}: {}", args, want, err);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_patc")).args(["r.pat", "-o", "rbin"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(want) && !err.contains("panicked"), "patc {}: {}", want, err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `@copy` class value (one with a str field: a box in every mode) is a
/// copy wherever it is stored (spec/ownership.md): in `Some(q)`, an enum
/// variant's payload, a Channel's `send`, `Ok(q)`, an Option's
/// `unwrap_or`, a list's `append` and `insert`, a program's method that
/// keeps it. A later change of q shows in none of them, in every mode
/// (tests/data/copy/stores.pat).
#[test]
fn copy_class_stores_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_copy_stores_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/copy/stores.pat"), dir.join("stores.pat")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "stores.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "1\n2\n3\n4\n5\n6\n7 7\n", "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `format(x, spec)`'s `0` flag and explicit sign, as Python's: the zeros
/// fill whatever the alignment unless a fill is given (`<05` of 42 is
/// `42000`), a string keeps its left alignment (`05` of "ab" is
/// `ab000`), and a sign written, `-` too, is a ValueError with a string
/// and with `c`; the same in every mode.
#[test]
fn format_zero_flag_and_sign_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_fmt_zero_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#""""format(x, spec) with the spec and the value from the arguments."""

from std.args import argv


def main():
    """Format a string (after s:), a float (with an f after it) or an int."""
    var a = argv()
    if a[1].starts_with("s:"):
        print("[" + format(a[1].slice(2, len(a[1])), a[0]) + "]")
    elif a[1].ends_with("f"):
        print("[" + format(a[1].slice(0, len(a[1]) - 1).parse_float().unwrap(), a[0]) + "]")
    else:
        print("[" + format(a[1].parse_int().unwrap(), a[0]) + "]")
"#;
    std::fs::write(dir.join("f.pat"), src).unwrap();
    // python3 -I -c "print('[' + format(x, spec) + ']')"
    let cases: &[(&str, &str, &str)] = &[
        ("<05", "42", "[42000]"),
        ("<05", "-42", "[-4200]"),
        ("^05", "42", "[04200]"),
        (">05", "-42", "[00-42]"),
        ("x<05", "42", "[42xxx]"),
        (" <05", "42", "[42   ]"),
        ("<08,", "1234", "[1,234000]"),
        ("0=9,", "1234", "[0,001,234]"),
        ("=09,", "1234", "[0,001,234]"),
        ("<#08x", "255", "[0xff0000]"),
        ("<010", "-1.5f", "[-1.5000000]"),
        ("05", "-4", "[-0004]"),
        ("05", "s:ab", "[ab000]"),
        ("<05", "s:ab", "[ab000]"),
        (">05", "s:ab", "[000ab]"),
        ("<05c", "65", "[A0000]"),
        ("-c", "65", "panic: ValueError: Sign not allowed with integer format specifier 'c'"),
        (" c", "65", "panic: ValueError: Sign not allowed with integer format specifier 'c'"),
        ("-5", "s:ab", "panic: ValueError: Sign, '=', '#' and grouping are not allowed with a string"),
        ("=5", "s:ab", "panic: ValueError: Sign, '=', '#' and grouping are not allowed with a string"),
    ];
    for (mode, c) in every_mode_commands(&dir, "f.pat") {
        for (spec, value, want) in cases {
            let out = Command::new(c.get_program()).args(c.get_args()).args([spec, value]).current_dir(&dir).output().unwrap();
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert_eq!(text.lines().last().unwrap_or(""), *want, "{} {} {}", mode, spec, value);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file inside a project whose `pat.toml` does not read: `patc`, `pat
/// run`, `pat run --interp` and `pat check` stop with the manifest's
/// error, naming it and its line, instead of building the file without
/// its project.
#[test]
fn a_broken_manifest_is_reported() {
    let dir = std::env::temp_dir().join(format!("pat_cli_broken_manifest_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pat.toml"), "[package]\nname = demo\n").unwrap();
    std::fs::write(dir.join("main.pat"), "\"\"\"M.\"\"\"\n\nprint(1)\n").unwrap();
    let runs: Vec<(&str, Vec<&str>)> = vec![
        (env!("CARGO_BIN_EXE_patc"), vec!["main.pat", "-o", "m"]),
        (env!("CARGO_BIN_EXE_pat"), vec!["run", "main.pat"]),
        (env!("CARGO_BIN_EXE_pat"), vec!["run", "--interp", "main.pat"]),
        (env!("CARGO_BIN_EXE_pat"), vec!["check"]),
    ];
    for (bin, args) in runs {
        let out = Command::new(bin).args(&args).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stdout));
        assert!(err.contains("pat.toml") && err.contains("line 2: expected a quoted string, found `demo`"), "{:?}: {}", args, err);
        assert!(String::from_utf8_lossy(&out.stdout).is_empty(), "{:?}", args);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `pat audit` attributes a std function called before a local of the
/// same name is bound (`read_file(p)` then `var read_file = ...`): the
/// call is std's, an fs-read; the uses after the binding are the local's.
#[test]
fn audit_sees_a_call_before_a_shadowing_local() {
    let base = std::env::temp_dir().join(format!("pat_cli_audit_shadow_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    audit_pkg(
        &base.join("lib"),
        "lib",
        "",
        "",
        "from std.fs import read_file",
        "def size(p: str) -> int:\n    \"\"\"A size.\n\n    p: a path.\n    returns: it.\n    \"\"\"\n    var n = 0\n    if read_file(p).is_ok():\n        n = 1\n    var read_file = 3\n    return n + read_file\n",
    );
    let app = base.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("pat.toml"), "[package]\nname = \"app\"\nentry = \"main.pat\"\n\n[dependencies]\nlib = { path = \"../lib/src\" }\n").unwrap();
    std::fs::write(app.join("main.pat"), "\"\"\"App.\"\"\"\nfrom lib.lib import size\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(size(\"x\"))\n").unwrap();
    let (ok, out, err) = pat(&app, &["audit"]);
    let out = with_slashes(out);
    assert!(ok, "{}{}", out, err);
    assert!(out.contains("capabilities: fs-read") && out.contains("src/lib.pat:11:8  read_file"), "{}", out);
    let _ = std::fs::remove_dir_all(&base);
}

/// Runs tests/data/<sub>/<name>.pat in every mode (interpreter, JIT,
/// patc, patc --release) from a fresh directory: each mode's stdout is
/// tests/data/<sub>/<name>.txt, and its stderr holds `err` (a panic's
/// message) when given, with a failing status.
fn data_program_in_every_mode(sub: &str, name: &str, err: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("pat_cli_{}_{}_{}", sub, name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(sub);
    std::fs::copy(data.join(format!("{}.pat", name)), dir.join("t.pat")).unwrap();
    let want = here(&std::fs::read_to_string(data.join(format!("{}.txt", name))).unwrap());
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, stderr);
        match err {
            Some(e) => assert!(!out.status.success() && stderr.contains(e), "{}: {}", mode, stderr),
            None => assert!(out.status.success(), "{}: {}", mode, stderr),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/range/huge.pat: a range is iterated a value at a time
/// (`for x in range(0, 10**18): break` allocates nothing), a step past
/// an int's range ends the loop, an index counts from the exact count,
/// and `len()` of a range of 2**64 - 1 values is an integer overflow, in
/// every mode.
#[test]
fn huge_ranges_in_every_mode() {
    data_program_in_every_mode("range", "huge", Some("RuntimeError: integer overflow"));
}

/// tests/data/net/bounds.pat: a port out of 0..=65535 is an IoError
/// (EINVAL) for listen and connect, and a read of 2**62 bytes returns
/// what has arrived, in every mode (the interpreter took the port
/// modulo 65536 and aborted on the read's allocation).
#[test]
fn net_port_and_read_bounds_in_every_mode() {
    data_program_in_every_mode("net", "bounds", None);
}

/// tests/data/traits/throws.pat: what a trait's method raises, called
/// through a bound, reaches the caller's `except` in every mode (the
/// compiled ones ended the program).
#[test]
fn trait_errors_through_a_bound_in_every_mode() {
    data_program_in_every_mode("traits", "throws", None);
}

/// tests/data/ptr/typed.pat: std.ptr's functions take their type
/// argument at the call, `alloc[uint8](n)`, in every mode.
#[test]
fn pointer_type_arguments_in_every_mode() {
    data_program_in_every_mode("ptr", "typed", None);
}

/// tests/data/try/panic.pat: a panic in a try's body, a handler, its else, a
/// generator or a task runs the drops of the values in use and no finally,
/// in every mode.
#[test]
fn a_panic_runs_no_finally_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_try_panic_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/try/panic.pat"), dir.join("t.pat")).unwrap();
    let whole = "the inner finally\ndrop inner\nthe outer finally\ndrop held 0\n0\n";
    let index = "panic: IndexError: list index out of bounds\n";
    let cases = [
        (format!("{0}{0}main's finally\n", whole), ""),
        ("drop inner\ndrop held 1\n".to_string(), index),
        ("drop inner\ndrop held 2\n".to_string(), "panic: to the handler\n"),
        ("drop inner\ndrop held 3\n".to_string(), index),
        (String::new(), index),
        ("drop inner\ndrop held 1\n".to_string(), index),
    ];
    for (mode, c) in every_mode_commands(&dir, "t.pat") {
        for (k, (want, panic)) in cases.iter().enumerate() {
            let o = Command::new(c.get_program()).args(c.get_args()).arg(k.to_string()).current_dir(&dir).output().unwrap();
            assert_eq!((&*String::from_utf8_lossy(&o.stdout), &*String::from_utf8_lossy(&o.stderr)), (want.as_str(), *panic), "{} {}", mode, k);
            assert_eq!(o.status.success(), panic.is_empty(), "{} {}", mode, k);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/try/finally.pat: a finally that raises or returns
/// replaces the body's raise, as Python's, in every mode (the
/// interpreter kept the body's).
#[test]
fn finally_replaces_the_body_raise_in_every_mode() {
    data_program_in_every_mode("try", "finally", None);
}

/// tests/data/try/close_panic.pat: a generator let go at a yield whose
/// finally panics ends the program with that panic after the statement
/// letting it go, in every mode (the interpreter's close lost the
/// panic to the GeneratorExit it closed with).
#[test]
fn generator_close_panic_in_every_mode() {
    data_program_in_every_mode("try", "close_panic", Some("panic: closing failed"));
}

/// `@panics("text")` tests: from one compile, from a compile each (the file
/// has a `main`), and in the interpreter.
#[test]
fn pat_test_expects_a_panic() {
    let dir = std::env::temp_dir().join(format!("pat_cli_panics_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/panics/ends.pat")).unwrap();
    std::fs::write(dir.join("ends.pat"), &src).unwrap();
    std::fs::write(dir.join("with_main.pat"), format!("{}\ndef main():\n    \"\"\"Its own.\"\"\"\n    print(1)\n", src)).unwrap();
    for args in [&["test", "ends.pat"][..], &["test", "with_main.pat"][..], &["test", "--interp", "ends.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(!ok, "{:?}: {}{}", args, out, err);
        let f = args.last().unwrap();
        for (name, end) in [
            ("whole", None),
            ("part", None),
            ("fault", None),
            ("any", None),
            ("never", None),
            ("joined", None),
            ("quiet", Some("quiet\nexpected a panic whose message contains \"boom\": the test ended without it")),
            ("exits", Some("expected a panic whose message contains \"boom\": the test ended without it")),
            ("raises", Some("error: ValueError: boom\nexpected a panic whose message contains \"boom\": the test ended without it")),
            ("other", Some("panic: bang\nexpected a panic whose message contains \"boom\": the panic says something else")),
        ] {
            let line = format!("{}::test_{} ... {}\n", f, name, if end.is_some() { "FAILED" } else { "ok" });
            assert!(out.contains(&line), "{:?}: no {:?} in {}", args, line, out);
            if let Some(end) = end {
                let shown = format!("---- {}::test_{} ----\n{}\n", f, name, end);
                assert!(out.contains(&shown), "{:?}: no {:?} in {}", args, shown, out);
            }
        }
        assert!(out.contains("6 passed, 4 failed"), "{:?}: {}", args, out);
    }
    // a program that imports the file: a function like another there
    std::fs::write(dir.join("uses.pat"), "\"\"\"Uses it.\"\"\"\n\nimport ends\n\ndef main():\n    \"\"\"One test, called.\"\"\"\n    ends.test_quiet()\n").unwrap();
    let (ok, out, err) = pat(&dir, &["run", "uses.pat"]);
    assert!(ok && out == "quiet\n", "{}{}", out, err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// tests/data/ptr/ptr_of.pat: a table of every element type, a text, an
/// empty one, read at the address `ptr_of` gives, in every mode.
#[test]
fn the_address_of_a_table_in_every_mode() {
    data_program_in_every_mode("ptr", "ptr_of", None);
}

/// `ptr_of` of a file's bytes, and of a value the program computes.
#[test]
fn ptr_of_takes_what_is_laid_out() {
    let dir = std::env::temp_dir().join(format!("pat_cli_ptr_of_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bytes: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.join("big.bin"), &bytes).unwrap();
    let head = "\"\"\"T.\"\"\"\n\nfrom std.ptr import ptr_of\n\n";
    let big = format!(
        "{}BIG = embed_bytes(\"big.bin\")\n\ndef main():\n    \"\"\"M.\"\"\"\n    unsafe:\n        p = ptr_of(BIG)\n        print(p[0], p[250], p[251], p[699999], len(BIG))\n",
        head
    );
    std::fs::write(dir.join("big.pat"), big).unwrap();
    for args in [&["run", "big.pat"][..], &["run", "--interp", "big.pat"][..]] {
        let (ok, out, err) = pat(&dir, args);
        assert!(ok && out == "0 250 0 211 700000\n", "{:?}: {}{}", args, out, err);
    }
    let made = format!("{}def one() -> list[int]:\n    \"\"\"One.\n\n    returns: a list\n    \"\"\"\n    return [1]\n\nMADE = one()\n\ndef main():\n    \"\"\"M.\"\"\"\n    unsafe:\n        print(ptr_of(MADE)[0])\n", head);
    std::fs::write(dir.join("made.pat"), made).unwrap();
    for args in [&["run", "made.pat"][..], &["run", "--interp", "made.pat"][..]] {
        let (ok, _, err) = pat(&dir, args);
        assert!(!ok && err.contains("`ptr_of(MADE)`: `MADE` is no constant table"), "{:?}: {}", args, err);
    }
}

/// tests/data/never/calls.pat: the functions declared `-> Never` and what
/// follows their calls (branches of every representation, a match, a try,
/// a move, a bound), up to the `exit(3)` of the last, in every mode.
#[test]
fn never_functions_in_every_mode() {
    data_program_in_every_mode("never", "calls", Some(""));
}

/// tests/data/never/broken.pat: a C function declared `-> Never` that
/// returns ends the program there, in every mode.
#[test]
fn a_broken_never_promise_panics_in_every_mode() {
    data_program_in_every_mode("never", "broken", Some("panic: RuntimeError: a function declared `-> Never` returned"));
}

/// tests/data/num/swap_bytes.pat: the bytes in the other order, on every
/// integer type and on a simd's lanes, in every mode.
#[test]
fn swap_bytes_in_every_mode() {
    data_program_in_every_mode("num", "swap_bytes", None);
}

/// tests/data/num/wrapping.pat: `K.wrapping(x)` gives the low bits of an
/// integer of any type, and `ptr_at` takes a uint64, in every mode.
#[test]
fn wrapping_conversions_in_every_mode() {
    data_program_in_every_mode("num", "wrapping", None);
}

/// tests/data/num/big_counts.pat: an int exponent or shift count past
/// 32 bits is taken whole in every mode (`0 ** 2**32` is 0, `1 << 2**32`
/// a shift overflow; both read the count modulo 2**32 before).
#[test]
fn big_exponents_and_shifts_in_every_mode() {
    data_program_in_every_mode("num", "big_counts", Some("RuntimeError: shift overflow"));
}

/// tests/data/borrowing/receiver_spelling.pat: `self: var A` is `var
/// self` and `self: own A` is `own self` (ISSUES #82): the calls a
/// changeable place allows print the same text in the four modes.
#[test]
fn annotated_receivers_in_every_mode() {
    let want = "5\ndrop 5\n0\n5 [1, 4]\n12 21\ntake 31\ndrop 31\ndrop 1\nfinish 1\nend\ndrop 12\ndrop 21\ndrop 5\n";
    for (mode, out) in borrowing_in_four_modes("receiver_spelling", "receiver_spelling.pat") {
        assert_eq!(out, want, "{}", mode);
    }
}

/// A mutating method called where the receiver may not change is the
/// same compile error for both spellings of the receiver, in the four
/// modes (ISSUES #82: `self: var A` was accepted everywhere).
#[test]
fn mutating_receivers_refused_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_receivers_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // the program: the receivers (of A.bump, G.put, the trait's up and
    // C.up), a statement of a non-mutating method of C, then the rest
    let program = |r: [&str; 4], inner: &str, rest: &str| {
        format!(
            "\"\"\"T.\"\"\"\n\nclass A:\n    \"\"\"A.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    def bump({}):\n        \"\"\"B.\"\"\"\n        self.n += 1\n\n\
             class G[T]:\n    \"\"\"G.\n\n    v: v.\n    \"\"\"\n    v: T\n\n    def put({}, x: own T):\n        \"\"\"P.\n\n        x: x.\n        \"\"\"\n        self.v = x\n\n\
             trait Up:\n    \"\"\"U.\"\"\"\n    def up({})\n\n\
             class C:\n    \"\"\"C.\n\n    a: a.\n    \"\"\"\n    a: A\n\n    @trait(Up)\n    def up({}):\n        \"\"\"U.\"\"\"\n        self.a.bump()\n\n    def look(self):\n        \"\"\"L.\"\"\"\n        {}\n\n\
             K = A(5)\n\n{}\n",
            r[0], r[1], r[2], r[3], inner, rest
        )
    };
    let in_main = |body: &str| format!("def main():\n    \"\"\"M.\"\"\"\n    {}", body.replace('\n', "\n    "));
    let cases = [
        ("pass", in_main("x = A(1)\nx.bump()"), "cannot call mutating method `bump` on immutable binding `x`"),
        ("pass", in_main("K.bump()"), "cannot call mutating method `bump` on immutable binding `K`"),
        ("pass", in_main("xs = [A(1)]\nfor a in xs:\n    a.bump()"), "cannot call mutating method `bump` on a shared borrow of `a`"),
        ("pass", in_main("if true:\n    x = A(1)\n    x.bump()"), "cannot call mutating method `bump` on immutable binding `x`"),
        ("pass", in_main("c = C(A(2))\nc.a.bump()"), "cannot call mutating method `bump` on immutable binding `c`"),
        ("pass", in_main("xs = [A(2)]\nxs[0].bump()"), "cannot call mutating method `bump` on immutable binding `xs`"),
        ("pass", in_main("g = G(1)\ng.put(3)"), "cannot call mutating method `put` on immutable binding `g`"),
        ("pass", in_main("c = C(A(2))\nc.up()"), "cannot call mutating method `up` on immutable binding `c`"),
        ("pass", in_main("match Some(A(1)):\n    case Some(a):\n        a.bump()\n    case None:\n        pass"), "cannot call mutating method `bump` on immutable binding `a` (bound by a `case` pattern)\n  help: take it into a local of another name: `var a2 = move a`"),
        ("pass", in_main("a = Arc(A(1))\na.bump()"), "cannot call mutating method `bump` through Arc[A]"),
        ("pass", "def p(a: A):\n    \"\"\"P.\n\n    a: a.\n    \"\"\"\n    a.bump()\n\ndef main():\n    \"\"\"M.\"\"\"\n    p(A(1))".to_string(), "cannot call mutating method `bump` on a shared borrow of `a` (a parameter)"),
        ("self.up()", in_main("pass"), "cannot call mutating method `up` on a shared borrow of `self`"),
        ("self.a.bump()", in_main("pass"), "cannot call mutating method `bump` on a shared borrow of `self`"),
    ];
    for (i, (inner, rest, want)) in cases.iter().enumerate() {
        let mut shown = Vec::new();
        for r in [["var self"; 4], ["self: var A", "self: var G[T]", "self: var Self", "self: var C"]] {
            std::fs::write(dir.join("t.pat"), program(r, inner, rest)).unwrap();
            let mut errs = Vec::new();
            for args in [&["run", "--interp", "t.pat"][..], &["run", "t.pat"][..]] {
                let (ok, out, err) = pat(&dir, args);
                assert!(!ok && out.is_empty(), "case {} {:?}: {}{}", i, args, out, err);
                errs.push(err);
            }
            for flags in [&[][..], &["--release"][..]] {
                let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t"]).args(flags).current_dir(&dir).output().unwrap();
                assert!(!st.status.success(), "case {} patc {:?}", i, flags);
                errs.push(String::from_utf8_lossy(&st.stderr).into_owned());
            }
            for e in &errs {
                assert!(e.contains(want), "case {} ({}): {}", i, r[0], e);
            }
            shown.push(errs);
        }
        assert_eq!(shown[0], shown[1], "case {}: both spellings", i);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Conn.set_timeout` (tests/data/tls/conn_timeout.pat, ISSUES #84): each
/// read and write of a TCP or Unix domain connection waits at most its
/// limit (`read: timed out`, `write: timed out`), a longer limit and none
/// let the answer come, and `tls_upgrade` keeps it, for its handshake and
/// for the reads that follow. Every mode std.net's TLS supports, run side
/// by side (one case waits 10 s: a slow machine's handshake fits).
#[test]
fn conn_timeouts_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_conn_timeout_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tls");
    let files = ["conn_timeout.pat", "ca.pem", "server.pem", "server.key"];
    for f in files {
        std::fs::copy(data.join(f), dir.join(f)).unwrap();
    }
    let (read, write) = ("IoError(\"read: timed out\")", "IoError(\"write: timed out\")");
    let silent = format!("{read} in time\n{read} in time\n{read}\n{write}\n{write}\n");
    let want = format!("{silent}{silent}late\nlate\n4\nIoError(\"tls localhost: handshake timed out\") in time\n{read} in time\nhello\n");
    let mut runs = Vec::new();
    for (i, (mode, mut c)) in every_mode_commands(&dir, "conn_timeout.pat").into_iter().enumerate() {
        // a directory each: they listen on a socket of the same name
        let own = dir.join(format!("run{}", i));
        std::fs::create_dir_all(&own).unwrap();
        for f in files {
            std::fs::copy(data.join(f), own.join(f)).unwrap();
        }
        c.current_dir(&own).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        runs.push((mode, c.spawn().unwrap()));
    }
    for (mode, child) in runs {
        let out = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connection bound without `var` is read and written in every mode
/// (the interpreter refused `c.write(...)` on one), and its
/// `set_timeout` is refused in every mode, as a mutating method.
#[test]
fn conn_receivers_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_cli_conn_receivers_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = |line: &str| {
        format!(
            "\"\"\"T.\"\"\"\n\nfrom std.net import connect, listen\n\nasync def go(l: Listener) -> none throws IoError:\n    \"\"\"G.\n\n    l: l.\n    throws IoError: e.\n    \"\"\"\n    \
             c = await connect(\"127.0.0.1\", l.port())\n    p = await l.accept()\n    {}\n    await c.write(\"hi\")\n    print(await p.read(2))\n    c.close()\n\n\
             def main() throws IoError:\n    \"\"\"M.\n\n    throws IoError: e.\n    \"\"\"\n    block_on(go(listen(\"127.0.0.1\", 0)?))\n",
            line
        )
    };
    std::fs::write(dir.join("t.pat"), program("pass")).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "t.pat") {
        let out = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "hi\n", "{}: {}", mode, String::from_utf8_lossy(&out.stderr));
    }
    std::fs::write(dir.join("t.pat"), program("c.set_timeout(1.0)")).unwrap();
    let want = "cannot call mutating method `set_timeout` on immutable binding `c`";
    for args in [&["run", "--interp", "t.pat"][..], &["run", "t.pat"][..]] {
        let (ok, _, err) = pat(&dir, args);
        assert!(!ok && err.contains(want), "{:?}: {}", args, err);
    }
    for flags in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["t.pat", "-o", "t"]).args(flags).current_dir(&dir).output().unwrap();
        assert!(!st.status.success() && String::from_utf8_lossy(&st.stderr).contains(want), "{:?}: {}", flags, String::from_utf8_lossy(&st.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A text beyond ASCII with a NUL inside (tests/data/str/nul_byte.pat): its
/// characters after the NUL, by `list`, `set`, an index in a runtime box
/// and `char`, are the text's in every mode.
#[test]
fn a_nul_inside_a_text_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/str/nul_byte.pat")).unwrap();
    runs_in_every_mode("text_nul", &src, "4 0 z y\n[y, z, é] [z] yy\n0 233\n");
}

/// A module constant bound to a text's characters or bytes
/// (tests/data/tables/texts.pat: `list("…")`, `encode_utf8("…")` of
/// std.crypto, `embed_bytes("path")`) reads the same in every mode, and a
/// function that reads one ahead of its statement is a NameError. A
/// module's own function named `encode_utf8` keeps its result.
#[test]
fn constant_texts_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tables/texts.pat")).unwrap();
    let codes: String = "a\n\t\"\\é漢😀\0z".chars().map(|c| format!("{}\n", c as u32)).collect();
    let want = "[a, \n, \t, \", \\, é, 漢, 😀, \0, z] 10 true z 0\n[195, 169, 230, 188, 162, 240, 159, 152, 128, 0, 122] 11 122 true\n[107, 101, 114, 110, 101, 108, 32, 195, 169] 1037 0 [] 0 []\n44 91 10 [112, 97, 99]\n".to_string() + &codes + "[a, b, c] b\nNone b true\n";
    runs_in_every_mode("texts", &src, &want);
    let own = "\"\"\"Its own.\"\"\"\n\ndef encode_utf8(s: str) -> list[uint8]:\n    \"\"\"Lengths.\n\n    s: a text.\n    returns: its length.\n    \"\"\"\n    return [uint8(s.byte_len())]\n\nB = encode_utf8(\"abc\")\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(B[0], len(B))\n";
    runs_in_every_mode("texts_own", own, "3 1\n");
    let early = "\"\"\"Early.\"\"\"\n\ndef first() -> char:\n    \"\"\"One.\n\n    returns: a character.\n    \"\"\"\n    return TABLE[0]\n\nprint(first())\nTABLE = list(\"ab\")\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(first())\n";
    for (mode, ok, _, err) in in_every_mode("texts_early", early) {
        assert!(mode == "check" || !ok && err.contains("NameError"), "{}: {}", mode, err);
    }
}

/// `static_alloc` (tests/data/ptr/static.pat): each region zeroed, at its
/// alignment (of a page, of more than a page), apart from the others, for
/// each kind of value; the same in every mode and on wasm.
#[test]
fn static_memory_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/static.pat")).unwrap();
    let want = "0 0 <null> true 0 0.0 false 0 simd[0.0, 0.0, 0.0, 0.0] 0.0\n7 511 255 true\n9 simd[1.0, 1.0, 1.0, 1.0] simd[0.0, 0.0, 0.0, 0.0] 0 0\n0 0 0 0 0\n0 10\n";
    runs_in_every_mode("static_memory", &src, want);
    if Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let dir = std::env::temp_dir().join(format!("pat_cli_static_wasm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pat"), &src).unwrap();
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr).to_string();
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Each module has its own regions, a program and a library alike, and a
/// name bound again leads to another one. A program's own `static_alloc`
/// is its function.
#[test]
fn static_memory_of_modules_and_libraries() {
    let dir = std::env::temp_dir().join(format!("pat_cli_static_modules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let side = "\"\"\"A module's memory.\"\"\"\n\nfrom std.ptr import static_alloc\n\nROOM: ptr[int] = static_alloc(2, align = 64)\n\ndef put(v: int) -> int:\n    \"\"\"Store.\n\n    v: a value.\n    returns: the one before.\n    \"\"\"\n    unsafe:\n        was = ROOM[1]\n        ROOM[1] = v\n        return was\n";
    let main = "\"\"\"Two modules' memory.\"\"\"\n\nimport side\nfrom std.ptr import static_alloc\n\nROOM: ptr[int] = static_alloc(2, align = 64)\nvar again: ptr[int] = static_alloc(1)\nfirst = again\nagain = static_alloc(1)\n\nexport def probe(v: int) -> int:\n    \"\"\"Both.\n\n    v: a value.\n    returns: a sum.\n    \"\"\"\n    unsafe:\n        ROOM[1] += v\n        again[0] += 100\n        return side.put(v * 10) + ROOM[1] + again[0] + first[0]\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(probe(1), probe(2), first == again, ROOM == side.ROOM)\n";
    std::fs::write(dir.join("side.pat"), side).unwrap();
    std::fs::write(dir.join("two.pat"), main).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "two.pat") {
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "101 213 false false\n", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    std::fs::write(dir.join("host.c"), "#include <stdio.h>\nlong long probe(long long);\nint main(void) { long long a = probe(1); printf(\"%lld %lld\\n\", a, probe(2)); return 0; }\n").unwrap();
    for flags in [&[][..], &["--release"][..]] {
        let mut args = vec!["two.pat", "--lib", "-o", "libtwo.a"];
        args.extend(flags);
        assert_eq!(library_run(&dir, &args, "host.c", "libtwo.a"), "101 213\n", "{:?}", flags);
    }
    let _ = std::fs::remove_dir_all(&dir);
    let own = "\"\"\"Its own.\"\"\"\n\ndef static_alloc(n: int, align: int = 2) -> int:\n    \"\"\"A product.\n\n    n: a number.\n    align: another.\n    returns: it.\n    \"\"\"\n    return n * align\n\nA = static_alloc(4)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(A, static_alloc(4, align = 5))\n";
    runs_in_every_mode("static_own", own, "8 20\n");
}

/// What `static_alloc` refuses, at its place, whatever the mode; the
/// interpreter names a `free` and a `resize` of its memory.
#[test]
fn static_memory_errors() {
    let dir = std::env::temp_dir().join(format!("pat_cli_static_errors_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let place = "`static_alloc` makes memory that is part of the program: it is the whole value of a binding at the module's top level (`NAME: ptr[T] = static_alloc(n)`)\n  help: `alloc(n)`, inside `unsafe`, makes memory while the program runs";
    let cases = [
        ("A: ptr[int] = static_alloc(0)", "5:28", "the number of values is at least 1"),
        ("N = 2 - 3\nA: ptr[int] = static_alloc(N)", "6:28", "`static_alloc(-1)`: the number of values is at least 1"),
        ("var N = 3\nA: ptr[int] = static_alloc(N)", "6:28", "number of values is a constant expression"),
        ("A: ptr[int] = static_alloc(1, align = len(\"abcd\"))", "5:39", "alignment is a constant expression"),
        ("A: ptr[int] = static_alloc(2, align = 24)", "5:39", "alignment is a power of two, not 24"),
        ("A: ptr[int] = static_alloc(2, align = 0)", "5:39", "alignment is a power of two, not 0"),
        ("A: ptr[int] = static_alloc(2, align = 4)", "5:39", "alignment is at least 8, the width its values are aligned to, not 4"),
        ("A: ptr[uint8] = static_alloc(2, 1 << 22)", "5:33", "alignment is at most 2097152 (2 MB), not 4194304"),
        ("A: ptr[uint32] = static_alloc(1 << 62)", "5:31", "`static_alloc(4611686018427387904)` of values of 4 bytes: it holds at most 1073741824 bytes (1 GB)"),
        ("A: ptr[uint8] = static_alloc((1 << 30) + 1)", "5:30", "it holds at most 1073741824 bytes (1 GB)"),
        ("A = static_alloc(4)", "5:5", "the element type of this `static_alloc` is not known: annotate the binding"),
        ("A: ptr[str] = static_alloc(4)", "5:15", "`static_alloc` starts as zeros, which are no `str`"),
        ("A: ptr[float16] = static_alloc(4)", "5:19", "a `ptr[float16]` is not supported in the compiled modes yet"),
        ("if true:\n    A: ptr[int] = static_alloc(4)", "6:19", place),
        ("A: list[ptr[int]] = [static_alloc(4)]", "5:22", place),
        ("def f() -> none:\n    \"\"\"One.\"\"\"\n    var a: ptr[int] = static_alloc(4)", "7:23", place),
        ("A: ptr[int] = static_alloc()", "5:15", "static_alloc(n, align = N)"),
        ("A: ptr[int] = static_alloc(1, size = 9)", "5:38", "`static_alloc` has no parameter to name `size`"),
    ];
    let (pat, patc) = (env!("CARGO_BIN_EXE_pat"), env!("CARGO_BIN_EXE_patc"));
    for (i, (src, at, want)) in cases.iter().enumerate() {
        std::fs::write(dir.join("t.pat"), format!("\"\"\"Errors.\"\"\"\n\nfrom std.ptr import static_alloc\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", src)).unwrap();
        let modes = [(pat, &["run", "t.pat"][..]), (pat, &["run", "--interp", "t.pat"]), (patc, &["--release", "t.pat", "-o", "t"])];
        for (bin, mode) in &modes[i % 3..=i % 3] {
            let o = Command::new(bin).args(*mode).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            assert!(!o.status.success() && err.contains(&format!("t.pat:{}: error: ", at)) && err.contains(want), "{} {:?}: {}", src, mode, err);
        }
    }
    for m in ["free()", "resize(9)"] {
        std::fs::write(dir.join("t.pat"), format!("\"\"\"Given back.\"\"\"\n\nfrom std.ptr import static_alloc\n\nA: ptr[int] = static_alloc(4)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        A.{}\n", m)).unwrap();
        let o = Command::new(pat).args(["run", "--interp", "t.pat"]).current_dir(&dir).output().unwrap();
        assert!(String::from_utf8_lossy(&o.stderr).contains("this memory is the program's (`static_alloc`, `ptr_of`), never given back"), "{}: {}", m, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program in every mode and on wasm.
fn runs_everywhere(tag: &str, src: &str, want: &str) {
    runs_in_every_mode(tag, src, want);
    if !Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pat_cli_{}_wasm_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.pat"), src).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&st.stderr).to_string();
    if st.status.success() {
        let run = Command::new("wasmtime").args(["run", "a.wasm"]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), want, "wasm");
    } else {
        assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `@c_layout` classes of tests/data/ptr/layout.pat as C declares them.
const LAYOUT_C: &str = r#"#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
struct Frame { uint64_t x[31], sp, elr, spsr, esr, far, fpsr, fpcr, q[64]; };
struct Point { uint8_t a; float b; int16_t c; struct Point *next; };
struct __attribute__((packed)) Packed { uint8_t a; uint32_t b; double c; struct Point p; int16_t ks[3]; };
struct __attribute__((aligned(64))) Lines { uint8_t v; struct Point pts[4]; int32_t m[2][3]; };
struct __attribute__((packed, aligned(4))) Mixed { uint8_t a; uint16_t b; uint32_t c; uint8_t n[sizeof(struct Point) - 1]; };
#define S(t) (int)sizeof(struct t)
#define O(t, f) (int)offsetof(struct t, f)
int main(void) {
    printf("%d %d %d %d %d %d %d %d %d\n", S(Frame), O(Frame, sp), O(Frame, elr), O(Frame, spsr), O(Frame, esr), O(Frame, far), O(Frame, fpsr), O(Frame, fpcr), O(Frame, q));
    printf("%d %d %d %d\n", S(Point), O(Point, b), O(Point, c), O(Point, next));
    printf("%d %d %d %d %d %d\n", S(Packed), O(Packed, b), O(Packed, c), O(Packed, p), O(Packed, p.next), O(Packed, ks));
    printf("%d %d %d\n", S(Lines), O(Lines, pts), O(Lines, m));
    printf("%d %d %d %d\n", S(Mixed), O(Mixed, b), O(Mixed, c), O(Mixed, n));
    return 0;
}
"#;

/// `@c_layout` classes (std.ptr) in every mode: the sizes and the offsets
/// are the C compiler's, a field is read and written in place (nested, in
/// arrays, packed, with one evaluation of its indices), a copy is of the
/// bytes.
#[test]
fn c_layout_in_every_mode() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/layout.pat")).unwrap();
    let numbers = "816 248 256 264 272 280 288 296 304\n24 4 8 16\n43 1 5 13 29 37\n128 8 104\n32 1 3 7\n";
    let dir = std::env::temp_dir().join(format!("pat_cli_layout_c_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("l.c"), LAYOUT_C).unwrap();
    let st = Command::new(patc::codegen::host_cc()).args(["l.c", "-o", "l"]).current_dir(&dir).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    assert_eq!(lines_of(&Command::new(dir.join("l")).output().unwrap().stdout), numbers, "the C compiler's");
    let _ = std::fs::remove_dir_all(&dir);
    let want = "at 3\nat 1\n9 5 4 0\n9 5 4\n77 77\nat 1\n200 3735928559 3.0 0.25 true -3 -4 0\n3735928559 86\n3735928559 -4\nat 2\nat 2\nat 1\nat 2\n9 2.5 12 12 0\nat 3\n[0, -11, 12] 9\n4 true\n3\n";
    runs_everywhere("c_layout", &src, &format!("{}{}", numbers, want));
    let elf = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/elf.pat")).unwrap();
    runs_everywhere("c_layout_elf", &elf, "64 2 183 1 1074266112 64 264\n0 64 56 3 64 7 6\n");
}

/// A structure shared with C both ways: one of the C library's in every
/// mode (`struct tm`, its address given and returned), and one a host
/// program and a library hand to each other, a nested one and an array
/// among its fields.
#[test]
fn c_layout_is_shared_with_c() {
    #[cfg(unix)]
    let tm = r#""""C's date."""

from std.ptr import alloc

@c_layout
class Tm:
    """`struct tm`.

    sec: seconds.
    min: minutes.
    hour: hours.
    mday: the day.
    mon: the month, from 0.
    year: from 1900.
    rest: the days of the week and of the year, summer time.
    gmtoff: seconds from UTC.
    zone: its name.
    """

    sec: int32
    min: int32
    hour: int32
    mday: int32
    mon: int32
    year: int32
    rest: array[int32, 3]
    gmtoff: int
    zone: ptr[uint8]

extern "C":
    fn gmtime_r(t: ptr[int], out: ptr[Tm]) -> ptr[Tm]
    fn timegm(t: ptr[Tm]) -> int

def main():
    """Run."""
    unsafe:
        t: ptr[int] = alloc(1)
        out: ptr[Tm] = alloc(2)
        t[0] = 86400 * 366 + 3661
        r = gmtime_r(t, out.offset(1))
        print(r == out.offset(1), r[0].year, r[0].mon, r[0].mday, r[0].hour, out[1].min, out[1].sec, out[0].year)
        out[1].year += 10
        print(timegm(out.offset(1)), r[0].rest[1], r[0].gmtoff, r[0].zone.is_null())
"#;
    // (`gmtime_r`, `timegm` and the last two fields are POSIX's)
    #[cfg(unix)]
    runs_in_every_mode("c_layout_tm", tm, "true 71 0 2 1 1 1 0\n347245261 1 0 false\n");
    let dir = std::env::temp_dir().join(format!("pat_cli_layout_shared_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.pat"), r#""""A structure of the host's."""

@c_layout
class In:
    """Inside.

    n: a number.
    f: a float.
    """

    n: int16
    f: float32

@c_layout
class S:
    """Shared.

    tag: a byte.
    ins: two of them.
    total: a sum.
    next: another one.
    """

    tag: uint8
    ins: array[In, 2]
    total: float
    next: ptr[S]

extern "C":
    fn host_tag(s: ptr[S]) -> int32

export def work(s: ptr[S], n: int) -> float:
    """Sums, and marks.

    s: the structures.
    n: how many.
    returns: the sum.
    """
    var sum = 0.0
    unsafe:
        for i in range(n):
            s[i].total = float(s[i].ins[0].f) * float(s[i].ins[1].n)
            sum += s[i].total
            s[i].ins[1].f = float32(i)
            s[i].tag = uint8(host_tag(s.offset(i)) + 1)
        s[n - 1].next = s
        s[0].ins[0] = s[1].ins[1]
        return sum + s[n - 1].next[0].total
"#).unwrap();
    std::fs::write(dir.join("host.c"), "#include <stdint.h>\n#include <stdio.h>\nstruct In { int16_t n; float f; };\nstruct S { uint8_t tag; struct In ins[2]; double total; struct S *next; };\ndouble work(struct S *, int64_t);\nint32_t host_tag(struct S *s) { return s->tag * 2 + (int)s->ins[1].f; }\nint main(void) {\n  struct S s[2] = {{3, {{1, 0.5f}, {4, 9}}, 0, 0}, {5, {{2, 1.5f}, {6, 9}}, 0, 0}};\n  double r = work(s, 2);\n  printf(\"%g %d %d %g %d %g %g %d\\n\", r, s[0].tag, s[1].tag, s[1].total, s[0].ins[0].n, s[0].ins[0].f, s[1].ins[1].f, s[1].next == s);\n  return 0;\n}\n").unwrap();
    for flags in [&[][..], &["--release"][..]] {
        let mut args = vec!["s.pat", "--lib", "-o", "libs.a"];
        args.extend(flags);
        assert_eq!(library_run(&dir, &args, "host.c", "libs.a"), "13 7 12 9 6 1 1 1\n", "{:?}", flags);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two modules' classes of the same name, their constants and their sizes
/// in each other's layouts; the pointers in values, a lambda, a generator
/// and a generic function; a program's own `size_of` and `array`.
#[test]
fn c_layout_of_modules() {
    let dir = std::env::temp_dir().join(format!("pat_cli_layout_modules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("regs.pat"), "\"\"\"Registers.\"\"\"\n\nN = 3\n\n@c_layout\nclass R:\n    \"\"\"Some.\n\n    a: a byte.\n    b: half words.\n    \"\"\"\n    a: uint8\n    b: array[uint16, N + 1]\n").unwrap();
    std::fs::write(dir.join("main.pat"), r#""""Two modules' layouts."""

import regs
from regs import R as Q
from std.ptr import alloc, offset_of, size_of, static_alloc

N = 7

@c_layout(align = N + 1)
class R:
    """Its own.

    a: a byte.
    b: half words.
    r: the other module's.
    q: bytes.
    """
    a: uint8
    b: array[uint16, N]
    r: regs.R
    q: array[uint8, size_of(regs.R) - regs.N]

BUF: ptr[R] = static_alloc(size_of(R))

class Holder:
    """Pointers in a value.

    p: one.
    ps: some.
    """
    p: ptr[R]
    ps: list[ptr[regs.R]]

def further[T](p: ptr[T], i: int) -> ptr[T]:
    """Further.

    p: where from.
    i: how many.
    returns: where.
    """
    unsafe:
        return p.offset(i)

def items(p: ptr[R]) -> Iterator[int]:
    """Each, one more.

    p: where.
    returns: the values.
    """
    unsafe:
        for i in range(3):
            p[0].b[i] += 1
            yield int(p[0].b[i])

def main():
    """Run."""
    print(size_of(R), size_of(regs.R), size_of(Q), offset_of(R, "r.b"), offset_of(R, "q"))
    unsafe:
        q: ptr[Q] = alloc(2)
        for i in range(4):
            further(q, 1)[0].b[i] = uint16(5 + i)
        BUF[2].r = q[1]
        h = Holder(BUF, [q, q.offset(1)])
        h.ps[1][0].b[2] -= 1
        h.p[2].r.b[0] = h.ps[1][0].b[2]
        print([h.p[2].r.b[i] for i in range(4)], h.ps[1][0].b[2])
        f = lambda i: int(h.p[i].r.b[3])
        print(f(2), list(items(BUF)))
"#).unwrap();
    for (mode, mut c) in every_mode_commands(&dir, "main.pat") {
        let o = c.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "40 10 10 18 26\n[6, 6, 7, 8] 6\n8 [1, 1, 1]\n", "{}: {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let own = "\"\"\"Its own names.\"\"\"\n\nclass array[T, N: int]:\n    \"\"\"A program's.\n\n    xs: values.\n    \"\"\"\n    xs: list[T]\n\ndef size_of(n: int) -> int:\n    \"\"\"Twice.\n\n    n: a number.\n    returns: it.\n    \"\"\"\n    return n * 2\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: array[int, 3] = array([1, 2])\n    print(size_of(4), a.xs[1], a)\n";
    runs_in_every_mode("c_layout_own", own, "8 2 array(xs = [1, 2])\n");
}

/// The REPL: a decorated class is one input, and its layout is known to
/// the next ones.
#[test]
fn c_layout_in_the_repl() {
    use std::io::Write;
    let input = "from std.ptr import alloc, size_of\nN = 3\n@c_layout(packed = true)\nclass C:\n    a: uint8\n    x: array[int32, N]\n\nM = size_of(C)\n@c_layout\nclass D:\n    c: C\n    y: array[uint8, M]\n\nprint(size_of(D), M)\ndef f(p: ptr[C]) -> int:\n    unsafe:\n        p[1].x[2] += 2\n        return int(p[1].x[2])\n\nunsafe:\n    p: ptr[C] = alloc(2)\n    print(f(p), f(p))\n\n";
    for args in [&["repl"][..], &["repl", "--interp"][..]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(out.contains("26 13\n") && out.contains("2 4\n"), "{:?}: {}{}", args, out, String::from_utf8_lossy(&o.stderr));
    }
}

/// What a `@c_layout` class refuses, at its place.
#[test]
fn c_layout_errors() {
    let dir = std::env::temp_dir().join(format!("pat_cli_layout_errors_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let class = |deco: &str, name: &str, field: &str| format!("{}\nclass {}:\n    \"\"\"One.\n\n    f: a field.\n    \"\"\"\n    f: {}\n", deco, name, field);
    let field = |t: &str| class("@c_layout", "E", t);
    // `body` in a function where p: ptr[C], d: ptr[D]
    let body = |lines: &str| {
        format!(
            "{}\n{}\ndef use():\n    \"\"\"One.\"\"\"\n    unsafe:\n        p: ptr[C] = alloc(2)\n        d: ptr[D] = alloc(2)\n{}",
            class("@c_layout", "C", "int\n    x: array[int32, 4]").replace("    f: a field.\n", "    f: a field.\n    x: four.\n"),
            class("@c_layout", "D", "C"),
            lines.lines().map(|l| format!("        {}\n", l)).collect::<String>()
        )
    };
    let whole = "a whole `C` is memory with C's layout, which is no value of its own";
    let held = "`C` is a `@c_layout` class: memory, reached through a `ptr[C]`";
    let c = class("@c_layout", "C", "int");
    let cases = [
        (field("bool"), "11:5", "not bool\n  help: C's `_Bool` is one byte and a `ptr[bool]`'s element 8"),
        (field("char"), "11:5", "not char\n  help: C's `char` is one byte"),
        (field("str"), "11:5", "a field of a `@c_layout` class is an int, a float, a number of a fixed width"),
        (field("list[int]"), "11:5", "not list[int]"),
        (field("float16"), "11:5", "not float16"),
        (field("array[bool, 3]"), "11:5", "not bool"),
        (field("Option[int]"), "11:5", "not Option[int]"),
        (field("E"), "11:5", "`E` holds itself: a `ptr[E]` is the address of another one"),
        (field("array[E, 2]"), "11:5", "`E` holds itself"),
        (field("array[uint8, size_of(E)]"), "11:29", "the layout of `E` depends on itself"),
        (field("Nothing"), "11:5", "unknown type `Nothing`"),
        (field("ptr[Nothing]"), "11:5", "unknown type `Nothing`"),
        (field("int = 3"), "11:5", "has no default"),
        (field("array[int]"), "11:5", "an array field is `array[T, N]`"),
        (field("array[int, 0]"), "11:5", "length is at least 1, not 0"),
        (field("array[int, M]"), "11:5", "length is a constant expression"),
        (format!("var M = 4\n{}", field("array[int, M]")), "12:5", "length is a constant expression"),
        (field("array[int, 1 << 40]"), "11:5", "`E` is larger than 1073741824 bytes (1 GB)"),
        (format!("{}\n    def m(self):\n        \"\"\"One.\"\"\"\n        pass\n", field("int")), "13:5", "has fields only"),
        (class("@c_layout\n@copy", "E", "int"), "6:1", "takes no other decorator"),
        (class("@c_layout", "E[T]", "int"), "5:1", "has no type parameters"),
        (class("@c_layout(align = 3)", "E", "int"), "5:1", "alignment is a power of two, not 3"),
        (class("@c_layout(align = 4)", "E", "int"), "5:1", "alignment is at least 8, its fields' own, not 4"),
        (class("@c_layout(align = 1 << 22)", "E", "int"), "5:1", "alignment is at most 2097152 (2 MB), not 4194304"),
        (class("@c_layout(size = 3)", "E", "int"), "5:11", "`@c_layout` has no option `size`"),
        (class("@c_layout(packed = 1)", "E", "int"), "5:20", "`packed` is `true` or `false`"),
        ("@c_layout\ndef f():\n    \"\"\"One.\"\"\"\n    pass\n".to_string(), "5:1", "`@c_layout` is a class's decorator, not a function's"),
        (body("q = p[0]"), "28:13", whole),
        (body("print(p[0])"), "28:15", whole),
        (body("var l = []\nl.append(p[0])"), "29:18", whole),
        (body("p[0] = 3"), "28:9", whole),
        (body("p[0].f = d[0].f"), "28:18", whole),
        (body("p[0] = d[0]"), "28:16", "type mismatch: expected C, found D"),
        (body("q = p[0].x"), "28:13", "read and write its elements in place (`p[0].x[i]`)"),
        (body("p[0].x[4] = 1"), "28:16", "the index is outside `array[int32, 4]`: 0 to 3"),
        (body("p[0].z = 1"), "28:9", "`C` has no attribute or method `z`"),
        (body("c = C(1)"), "28:13", "a `@c_layout` class is memory, not a value to make"),
        (body("c = C"), "28:13", "`C` is a `@c_layout` class, which is no value"),
        (body("p.read_volatile(0)"), "28:9", "a field's, not a whole `C`'s\n  help: `var f: ptr[uint32] = ptr_at(p.addr() + offset_of(C, \"field\"))`"),
        (body("print(size_of(int))"), "28:15", "`size_of` takes a `@c_layout` class"),
        (body("print(offset_of(C, \"z\"))"), "28:28", "`C` has no field `z`"),
        (body("print(offset_of(C))"), "28:15", "`offset_of` takes a class and a field's name"),
        (format!("{}\ndef g(c: C):\n    \"\"\"One.\n\n    c: one.\n    \"\"\"\n    pass\n", c), "13:1", held),
        (format!("{}\ndef g(c: list[C]):\n    \"\"\"One.\n\n    c: one.\n    \"\"\"\n    pass\n", c), "13:1", held),
        (format!("{}\n{}", c, class("", "K", "C")), "19:5", held),
        ("X: array[int, 3] = 3\n".to_string(), "5:20", "unknown type `array`\n  help: `array[T, N]` is the type of a `@c_layout` class's field"),
        // an instance that takes the value
        (format!("{}\ndef g[T](p: ptr[T]):\n    \"\"\"One.\n\n    p: where.\n    \"\"\"\n    unsafe:\n        var x = [p[0]]\n        print(len(x))\n\ndef use():\n    \"\"\"One.\"\"\"\n    unsafe:\n        p: ptr[C] = alloc(1)\n        g(p)\n", c), "19:18", whole),
    ];
    let (pat, patc) = (env!("CARGO_BIN_EXE_pat"), env!("CARGO_BIN_EXE_patc"));
    let mut wrong = Vec::new();
    for (i, (src, at, want)) in cases.iter().enumerate() {
        let call = if src.contains("def use") { "use()" } else { "print(1)" };
        std::fs::write(dir.join("t.pat"), format!("\"\"\"Errors.\"\"\"\n\nfrom std.ptr import alloc, offset_of, size_of\n\n{}\ndef main():\n    \"\"\"Run.\"\"\"\n    {}\n", src, call)).unwrap();
        let modes = [(pat, &["run", "t.pat"][..]), (pat, &["run", "--interp", "t.pat"]), (patc, &["--release", "t.pat", "-o", "t"])];
        for (bin, mode) in &modes[i % 3..=i % 3] {
            let o = Command::new(bin).args(*mode).current_dir(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            if o.status.success() || !err.contains(&format!("t.pat:{}: error: ", at)) || !err.contains(want) {
                wrong.push(format!("{} {:?}, {} {}: {}", src, mode, at, want, err));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The type of a pointer's elements, and of `[]` or a literal, is the
/// assigned place's, a module's `var` assigned in a function included
/// (issue 112: `g = alloc(2)` there left it unknown, and reading an element
/// crashed); tests/data/ptr/assigned.pat, in every mode and on wasm.
#[test]
fn an_assigned_pointer_has_its_places_type() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ptr/assigned.pat")).unwrap();
    let want = "function 0\n255\n255\nabove 200\nnested 0 0\naddress 0 9\nnull 5\ngeneric 0 0\nseveral 0 0.0 1.5\n0 7\nlocal 70000\n[200, 100]\noption 0 3\nmain 0 0\nmethod 0 0\nfields 0 0 0 4\nnode 8 true\nparameter 0 0\nargument 0 0\nresult 0\nuses 0 255\n0 254\n";
    runs_everywhere("assigned_pointer", &src, want);
}

/// A pointer whose element type nothing gives is an error at the call that
/// makes it, in every mode; so is another type assigned to a module's `var`
/// in a function.
#[test]
fn a_pointer_of_no_known_type_is_an_error() {
    let unknown = |f: &str| format!("the element type of this pointer is not known: annotate it (`var p: ptr[int] = {}(...)`)", f);
    let cases = [
        ("", "p = alloc(2)\nprint(p[0])", "8:13", unknown("alloc")),
        ("", "p = alloc(2)\np.free()", "8:13", unknown("alloc")),
        ("", "p = ptr_at(16)\nprint(p.addr())", "8:13", unknown("ptr_at")),
        ("var g = null()\n\n", "g = alloc(2)\nprint(g[0])", "10:13", unknown("alloc")),
        ("var g: ptr[uint8] = null()\n\n", "g = 3", "10:13", "type mismatch: expected ptr[uint8], found int".to_string()),
        ("var g: list[uint8] = []\n\n", "g = [2.5]", "10:13", "type mismatch".to_string()),
        ("", "p = alloc(2)\np[0] = uint8(1)\np[1] = 2.5", "10:16", "type mismatch: expected uint8, found float".to_string()),
    ];
    for (i, (module, body, at, want)) in cases.iter().enumerate() {
        let body: String = body.lines().map(|l| format!("        {}\n", l)).collect();
        let src = format!("\"\"\"Errors.\"\"\"\n\nfrom std.ptr import alloc, ptr_at\n\n{}def main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n{}", module, body);
        for (mode, ok, _, err) in in_every_mode(&format!("no_pointer_type_{}", i), &src) {
            assert!(!ok && err.contains(&format!("main.pat:{}: error: ", at)) && err.contains(want), "{} {}: {}", mode, src, err);
        }
    }
}

/// A std function's local with the name of a program's `var` is its own.
#[test]
fn a_programs_var_leaves_the_library_alone() {
    let names = ["i", "n", "x", "y", "s", "k", "c", "a", "b", "r", "p", "m", "out", "total", "v", "j", "acc", "result", "lo", "hi", "text", "at", "end", "start"];
    let vars: String = names.iter().map(|n| format!("var {} = (1, \"{}\")\n", n, n)).collect();
    let src = format!("\"\"\"Names.\"\"\"\n\n{}\ndef main():\n    \"\"\"Run.\"\"\"\n    print(sorted([3, 1]), \"a,b\".split(\",\"), sum([1, 2]), \"abc\".replace(\"a\", \"b\"), i)\n", vars);
    runs_in_every_mode("library_names", &src, "[1, 3] [a, b] 3 bbc (1, i)\n");
}

/// A module's function assigning a name that a module importing it has as
/// a `var` binds a local, of its own type; `from m import g` and `m.g` are
/// m's `var`, whose type an assignment takes.
#[test]
fn a_modules_local_is_apart_from_its_importers_var() {
    let dir = std::env::temp_dir().join(format!("pat_cli_module_vars_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("other.pat"), "\"\"\"A module.\"\"\"\n\nvar at: ptr[uint8] = null()\n\ndef three() -> int:\n    \"\"\"A local.\n\n    returns: 3.\n    \"\"\"\n    g = 3\n    return g\n\ndef read(i: int) -> uint8:\n    \"\"\"What `at` leads to.\n\n    i: where.\n    returns: it.\n    \"\"\"\n    unsafe:\n        return at[i]\n").unwrap();
    let main = |import: &str, name: &str| {
        format!("\"\"\"Two modules.\"\"\"\n\nfrom std.ptr import alloc\nimport other\n{}\nvar g = \"s\"\n\ndef make():\n    \"\"\"Room in the other module's.\"\"\"\n    unsafe:\n        {} = alloc(2)\n        print({}[0])\n\ndef main():\n    \"\"\"Run.\"\"\"\n    make()\n    print(other.three(), g, other.read(1))\n", import, name, name)
    };
    std::fs::write(dir.join("named.pat"), main("from other import at\n", "at")).unwrap();
    std::fs::write(dir.join("dotted.pat"), main("", "other.at")).unwrap();
    for file in ["named.pat", "dotted.pat"] {
        for (mode, mut c) in every_mode_commands(&dir, file) {
            let o = c.output().unwrap();
            assert_eq!(String::from_utf8_lossy(&o.stdout), "0\n3 s 0\n", "{} {}: {}", file, mode, String::from_utf8_lossy(&o.stderr));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A command run through a shell that ignores SIGPIPE, as a service's
/// parent may; its output is what `script` does with it.
fn through_shell(c: &Command, script: &str) -> std::process::Output {
    let mut sh = Command::new(shell());
    sh.args(["-c", &format!("trap '' PIPE; {}", script), "sh"]).arg(c.get_program()).args(c.get_args());
    if let Some(d) = c.get_current_dir() {
        sh.current_dir(d);
    }
    sh.stdin(std::process::Stdio::null()).output().unwrap()
}

/// What a command says, with its status, when its output is a pipe whose
/// reader has left.
#[cfg(unix)]
fn to_nobody(c: &Command) -> String {
    let o = through_shell(c, "{ sleep 0.2; \"$@\"; echo \"status $?\" >&2; } | :");
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[cfg(windows)]
fn to_nobody(c: &Command) -> String {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut c = again(c);
    let o = c.stdout(writer).stderr(std::process::Stdio::piped()).spawn().unwrap().wait_with_output().unwrap();
    format!("{}status {}\n", String::from_utf8_lossy(&o.stderr), o.status.code().unwrap())
}

/// The same command, to run once more.
#[cfg(windows)]
fn again(c: &Command) -> Command {
    let mut a = Command::new(c.get_program());
    a.args(c.get_args()).current_dir(c.get_current_dir().unwrap()).stdin(std::process::Stdio::null());
    a
}

/// A program whose printed text is refused says so and ends with status 1:
/// at a print, at an `eprint` or a `flush()` after one, and at its end.
#[test]
fn a_refused_print_ends_the_program() {
    let dir = std::env::temp_dir().join(format!("pat_cli_refused_print_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let closed = if cfg!(windows) { "The pipe is being closed. (os error 232)" } else { "Broken pipe (os error 32)" };
    // (the count bounds a program that would go on)
    let programs = [
        ("many", "    for i in range(3000000):\n        print(i)\n    eprint(\"went on\")\n", ""),
        ("task", "    t = spawn many()\n    print(t.join())\n    eprint(\"went on\")\n", ""),
        ("noted", "    print(\"a\")\n    eprint(\"noted\")\n    eprint(\"went on\")\n", "noted\n"),
        ("flushed", "    print(\"a\")\n    flush()\n    eprint(\"went on\")\n", ""),
        ("last", "    print(\"a\")\n", ""),
        ("exits", "    print(\"a\")\n    exit(0)\n", ""),
    ];
    for (name, body, before) in programs {
        let many = "def many() -> int:\n    \"\"\"Print.\n\n    returns: how many.\n    \"\"\"\n    for i in range(3000000):\n        print(i)\n    return 1\n\n";
        let src = format!("\"\"\"Print.\"\"\"\n\n{}def main():\n    \"\"\"Run.\"\"\"\n{}", if name == "task" { many } else { "" }, body);
        std::fs::write(dir.join("main.pat"), src).unwrap();
        for (mode, c) in every_mode_commands(&dir, "main.pat") {
            // the reader has left when the program starts
            let err = to_nobody(&c);
            assert_eq!(err, format!("{}error: print: {}\nstatus 1\n", before, closed), "{} {}", name, mode);
            if cfg!(target_os = "linux") {
                let o = through_shell(&c, "\"$@\" > /dev/full; echo \"status $?\" >&2");
                let err = String::from_utf8_lossy(&o.stderr);
                assert_eq!(err, format!("{}error: print: No space left on device (os error 28)\nstatus 1\n", before), "{} {}", name, mode);
            }
        }
    }
    // the program's own error is the one reported; no standard output is
    // no error
    std::fs::write(dir.join("main.pat"), "\"\"\"Print.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(\"a\")\n    print([1][2])\n").unwrap();
    for (mode, c) in every_mode_commands(&dir, "main.pat") {
        assert_eq!(to_nobody(&c), "panic: IndexError: list index out of bounds\nstatus 1\n", "{}", mode);
    }
    std::fs::write(dir.join("main.pat"), "\"\"\"Print.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(\"a\")\n    eprint(\"went on\")\n").unwrap();
    for (mode, c) in every_mode_commands(&dir, "main.pat") {
        let o = through_shell(&c, "\"$@\" >&-; echo \"status $?\" >&2");
        assert_eq!(String::from_utf8_lossy(&o.stderr), "went on\nstatus 0\n", "{}", mode);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without zlib's header, the error of a build says what to install.
// (its compiler is a shell script; on Windows zlib is pat's own)
#[cfg(unix)]
#[test]
fn a_missing_zlib_header_is_named() {
    let dir = std::env::temp_dir().join(format!("pat_cli_no_zlib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.pat"), "\"\"\"A.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n").unwrap();
    // a compiler that finds every header but that one
    std::fs::write(dir.join("nozlib"), "#!/bin/sh\ncase \" $* \" in\n*' -c '*) echo \"platform.h:21:10: fatal error: zlib.h: No such file or directory\" >&2; exit 1;;\nesac\nexec cc \"$@\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.join("nozlib"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", "main"]).env("CC", dir.join("nozlib")).current_dir(&dir).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains("finds no `zlib.h`") && err.contains("apt install zlib1g-dev") && !err.contains("fatal error"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}
