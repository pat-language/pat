//! The targets without an operating system (`patc --target aarch64-none`,
//! spec/tooling.md): the static library a program becomes leaves undefined
//! exactly the functions runtime/c/freestanding/program.txt lists, its
//! objects are the processor's and use nothing of a system; a program
//! that needs an operating system is refused with the place of each use;
//! the C library's functions the library brings answer as the host's.

use cranelift_object::object::{self, Object, ObjectSection, ObjectSymbol};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use patc::codegen::PLATFORM_FLAG;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A directory of the test's own, removed at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("pat_freestanding_target_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// patc for `target`: Ok when it compiles, else its errors.
fn patc(target: &str, src: &Path, out: &Path, more: &[&str]) -> Result<(), String> {
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["--target", target]).arg(src).arg("-o").arg(out).args(more).output().unwrap();
    let text = String::from_utf8_lossy(&o.stderr).to_string();
    if o.status.success() {
        return Ok(());
    }
    assert!(!out.exists(), "an output beside an error: {}", text);
    let errors = text.lines().filter(|l| l.contains("error")).collect::<Vec<_>>().join("\n");
    Err(if cfg!(windows) { errors.replace('\\', "/") } else { errors })
}

const PROGRAM: &str = r#""""A program for a machine without an operating system."""

class Page:
    """A page of memory.

    number: which.
    kind: what for.
    """
    number: int
    kind: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.kind}")

def check(n: int) -> int throws ValueError:
    """n, when it is not negative.

    n: the number.
    returns: n.
    throws ValueError: below 0.
    """
    if n < 0:
        raise ValueError(f"negative: {n}")
    return n

export def tick(n: int) -> int:
    """What an interrupt calls.

    n: a count.
    returns: the next one.
    """
    return n + 1

def main():
    """Run."""
    var xs = [3, 1, 2]
    xs.append(40)
    xs.sort()
    var d = {"a": 1.5, "b": 1e300}
    print(xs, d, f"{d["a"]:.3f} {d["b"]:e}", float("2.5"), 2.0 ** 0.3)
    var p = Page(17, "page")
    print(p)
    try:
        print(check(-5))
    except ValueError as e:
        print(f"caught: {e.message()}")
    print(xs[xs.len() + check_len(xs)])

def check_len(xs: list[int]) -> int:
    """Past the end: the index panics.

    xs: a list.
    returns: its length.
    """
    return xs.len()
"#;

/// The functions a list of runtime/c/freestanding names.
fn listed(file: &str) -> BTreeSet<String> {
    let text = std::fs::read_to_string(root().join("runtime/c/freestanding").join(file)).unwrap();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', '['])).map(String::from).collect()
}

/// What one object defines and needs; it is an ELF object for the
/// machine, without thread-locals, a global offset table, start-up tables
/// or unwinding ones.
fn read_object(name: &str, bytes: &[u8], machine: object::Architecture) -> (BTreeSet<String>, BTreeSet<String>) {
    let f = object::File::parse(bytes).unwrap_or_else(|e| panic!("{}: {}", name, e));
    assert_eq!((f.format(), f.architecture()), (object::BinaryFormat::Elf, machine), "{}", name);
    for s in f.sections() {
        let n = s.name().unwrap();
        for not in [".tdata", ".tbss", ".init_array", ".ctors", ".eh_frame", ".got"] {
            assert!(!n.starts_with(not), "{}: a section {}", name, n);
        }
    }
    let (mut defined, mut undefined) = (BTreeSet::new(), BTreeSet::new());
    for s in f.symbols() {
        let n = s.name().unwrap().to_string();
        assert!(s.kind() != object::SymbolKind::Tls, "{}: the thread-local {}", name, n);
        assert!(n != "_GLOBAL_OFFSET_TABLE_", "{}: a global offset table", name);
        if s.is_undefined() && !n.is_empty() {
            undefined.insert(n);
        } else if s.is_global() {
            defined.insert(n);
        }
    }
    (defined, undefined)
}

/// A static library as a linker reads it: its members (name, bytes) and
/// its index (symbol, the member it points at).
fn read_archive(bytes: &[u8]) -> (Vec<(String, &[u8])>, Vec<(String, String)>) {
    assert_eq!(&bytes[..8], b"!<arch>\n");
    let (mut at, mut members, mut index) = (8, Vec::new(), &bytes[..0]);
    let mut starts = std::collections::HashMap::new();
    while at < bytes.len() {
        let head = std::str::from_utf8(&bytes[at..at + 60]).unwrap();
        assert!(head.ends_with("`\n"), "a member's header at {}: {:?}", at, head);
        let (name, size): (&str, usize) = (head[..16].trim_end(), head[48..58].trim_end().parse().unwrap());
        let body = &bytes[at + 60..at + 60 + size];
        if name == "/" {
            index = body;
        } else {
            let name = name.strip_suffix('/').unwrap().to_string();
            starts.insert(at, name.clone());
            members.push((name, body));
        }
        at += 60 + size + size % 2;
    }
    let word = |i: usize| u32::from_be_bytes(index[4 * i..4 * i + 4].try_into().unwrap()) as usize;
    let count = word(0);
    let names = index[4 * count + 4..].split(|b| *b == 0).map(|n| String::from_utf8(n.to_vec()).unwrap());
    let symbols = names.take(count).enumerate().map(|(i, n)| (n, starts[&word(i + 1)].clone())).collect();
    (members, symbols)
}

/// Programs that reach the float instructions and most of the library.
const MODULES: &str = r#""""Std modules on a machine without an operating system."""

from std.array import ndarray
from std.json import json_dumps, json_loads
from std.math import erfinv, exp, floor, fma, hypot, log, sin, sqrt, trunc
from std.toml import toml_loads
from std.yaml import yaml_loads

def main() -> none throws ValueError:
    """Run.

    throws ValueError: a malformed text.
    """
    print(json_dumps(toml_loads("a = 1.5")), json_dumps(yaml_loads("b: [1, 2.5]")), json_dumps(json_loads("[1e400]")))
    print(sqrt(2.0), fma(0.1, 10.0, -1.0), floor(2.5), trunc(-2.5), hypot(3.0, 4.0), 2.0 ** 0.5)
    print(sin(1.0), exp(1.0), log(3.0), erfinv(0.3), 7.5 % 2.0, f"{1e307:.1%}")
    print(ndarray([1.0, 2.0]).sum())
"#;

/// simd_lanes.pat of the examples, and MODULES: the library leaves nothing
/// undefined outside program.txt; the object alone needs the core's, the
/// float functions' and object.txt's.
fn the_modules_need_the_lists(target: &str, machine: object::Architecture, dir: &Path) {
    let modules = dir.join("modules.pat");
    std::fs::write(&modules, MODULES).unwrap();
    for src in [modules, root().join("examples/simd_lanes.pat"), root().join("examples/simd.pat")] {
        let lib = dir.join("m.a");
        patc(target, &src, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (members, _) = read_archive(&bytes);
        let (mut runtime, mut support, mut all, mut undefined, mut object) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for (name, o) in &members {
            let (d, u) = read_object(name, o, machine);
            all.extend(d.clone());
            undefined.extend(u.clone());
            match name.as_str() {
                "prog.o" => object = u,
                "support.o" => support = d,
                _ => runtime.extend(d),
            }
        }
        let given = listed("program.txt");
        assert!(undefined.difference(&all).all(|s| given.contains(s)), "{} for {}: {:?}", src.display(), target, undefined.difference(&all));
        let alone = listed("object.txt");
        for s in object.difference(&runtime) {
            assert!(alone.contains(s), "{} for {}: the object needs `{}`, which runtime/c/freestanding/object.txt does not have", src.display(), target, s);
        }
        // AArch64 has instructions for the float32 roundings
        for s in alone.iter().filter(|_| target == "x86_64-none") {
            assert!(support.contains(s) || given.contains(s), "object.txt's `{}` is neither support.c's nor program.txt's", s);
        }
        for s in ["sqrt", "sqrtf"] {
            assert!(!object.contains(s), "{} for {}: a call of {}", src.display(), target, s);
        }
        if target == "aarch64-none" {
            assert!(!object.contains("fma"), "{}: a call of fma", src.display());
        }
    }
}

/// The library of a program and its object alone, held to the lists.
fn the_library_needs_the_list(target: &str, machine: object::Architecture) {
    let dir = Dir::new(target);
    the_modules_need_the_lists(target, machine, &dir.0);
    let (src, lib, obj) = (dir.0.join("prog.pat"), dir.0.join("prog.a"), dir.0.join("prog.o"));
    std::fs::write(&src, PROGRAM).unwrap();
    patc(target, &src, &lib, &[]).unwrap();
    let bytes = std::fs::read(&lib).unwrap();
    let (members, index) = read_archive(&bytes);
    let (mut defined, mut undefined, mut places) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for (name, object) in &members {
        let (d, u) = read_object(name, object, machine);
        places.extend(d.iter().map(|s| (s.clone(), name.clone())));
        defined.extend(d);
        undefined.extend(u);
    }
    for n in ["prog.o", "core.o", "math.o", "support.o"] {
        assert!(members.iter().any(|(m, _)| m == n), "{}: no {}", target, n);
    }
    let needed: BTreeSet<String> = undefined.difference(&defined).cloned().collect();
    assert_eq!(needed, listed("program.txt"), "{}: what the library leaves undefined, and runtime/c/freestanding/program.txt", target);
    for n in ["pat_init", "pat_top", "pat_main", "pat_start", "tick"] {
        assert!(defined.contains(n), "{}: no {}", target, n);
    }
    assert_eq!(index.into_iter().collect::<BTreeSet<_>>(), places, "{}: the archive's index", target);

    // `--release` changes nothing, nor does a second build; the object
    // alone is the library's member
    let again = dir.0.join("again.a");
    patc(target, &src, &again, &["--release"]).unwrap();
    assert!(std::fs::read(&again).unwrap() == bytes, "{}: another library with --release", target);
    patc(target, &src, &obj, &[]).unwrap();
    let alone = std::fs::read(&obj).unwrap();
    let member = members.iter().find(|(n, _)| n == "prog.o").unwrap().1;
    assert!(member == &alone[..], "{}: `-o x.o` is not the library's prog.o", target);
}

#[test]
fn the_aarch64_library_needs_the_listed_functions_only() {
    the_library_needs_the_list("aarch64-none", object::Architecture::Aarch64);
}

#[test]
fn the_x86_64_library_needs_the_listed_functions_only() {
    the_library_needs_the_list("x86_64-none", object::Architecture::X86_64);
}

/// Each program is refused, one error for each line that uses what the
/// target does not have.
#[test]
fn what_needs_an_operating_system_is_refused_at_its_place() {
    // the name, what is before main, main's lines, the errors (the line
    // of main, what it uses)
    type Case = (&'static str, &'static str, &'static str, &'static [(usize, &'static str)]);
    let helper = "def work(n: int) -> int:\n    \"\"\"Work.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n\n";
    let coroutine = "async def work(n: int) -> int:\n    \"\"\"Work.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n\n";
    let cases: &[Case] = &[
        ("files", "", "var t = read_file(\"x\")\nprint(t)\nwith f = open(\"y\", \"w\"):\n    f.write(\"a\")", &[(1, "std.fs (`read_file`)"), (3, "std.fs (`open`)"), (4, "std.fs (`f.write`)")]),
        ("stdin", "", "print(read_line())", &[(1, "std.fs (`read_line`)")]),
        ("sockets", "from std.net import listen", "var l = listen(\"a\", 3)", &[(1, "std.net (`listen`)")]),
        ("tasks", helper, "var t = spawn work(3)\nprint(t.join())", &[(1, "tasks and async (`spawn`"), (2, "tasks and async (`spawn`")]),
        ("async", coroutine, "print(block_on(work(3)))", &[(1, "tasks and async (`spawn`")]),
        ("clock", "from std.time import perf_counter", "print(1)\nprint(perf_counter())", &[(2, "clocks (std.time)")]),
        ("date", "from std.time import time_ns", "print(time_ns())", &[(1, "clocks (std.time)")]),
        ("sleep", "from std.time import sleep", "sleep(0.1)", &[(1, "tasks and async")]),
        ("channel", "from std.task import Channel", "var c: Channel[int] = Channel(3)\nc.send(1)", &[(1, "std.sync (`Channel`)"), (2, "std.sync (`c.send`)")]),
        ("arc", "from std.sync import Arc", "var a = Arc([1, 2])", &[(1, "std.sync (`Arc`)")]),
        ("environment", "from std.process import env_var", "print(env_var(\"HOME\"))", &[(1, "std.process (`env_var`)")]),
        ("process", "from std.process import run_process", "var o = run_process([\"ls\"])", &[(1, "std.process (`run_process`)")]),
        ("arguments", "", "print(argv())", &[(1, "program arguments (`argv`)")]),
        ("zlib", "from std.gzip import gunzip", "print(gunzip([1, 2]))", &[(1, "std.gzip (`gunzip`)")]),
        ("regex", "from std.re import regex", "var r = regex(\"a+\")", &[(1, "std.re (`regex`)")]),
        ("random", "from std.random import os_seed", "print(os_seed())", &[(1, "std.random (`os_seed`)")]),
        // its scanners read eight bytes at any address
        ("scanners", "from std.ptr import alloc\nfrom std.table import scan_floats", "unsafe:\n    var t: ptr[uint8] = alloc(9)\n    var x: ptr[float] = alloc(9)\n    print(scan_floats(t, 1, 9, uint8(9), x, 9, 0.0))", &[(4, "std.table (`scan_floats`)")]),
        ("python", "from std.python import py_eval", "print(py_eval(\"1\"))", &[(1, "std.python")]),
    ];
    let dir = Dir::new("refused");
    for (name, before, body, uses) in cases {
        let mut wrong = String::new();
        // whichever error the calls can raise, main declares it
        for throws in ["", "IoError", "ValueError"] {
            let doc = if throws.is_empty() { "    \"\"\"Run.\"\"\"\n".to_string() } else { format!("    \"\"\"Run.\n\n    throws {}: one.\n    \"\"\"\n", throws) };
            let sig = if throws.is_empty() { "def main():\n".to_string() } else { format!("def main() -> none throws {}:\n", throws) };
            let head = format!("\"\"\"Refused.\"\"\"\n\n{}\n{}{}", before, sig, doc);
            let first = head.lines().count();
            let body: String = body.lines().map(|l| format!("    {}\n", l)).collect();
            let (src, out) = (dir.0.join(format!("{}.pat", name)), dir.0.join(format!("{}.a", name)));
            std::fs::write(&src, format!("{}{}", head, body)).unwrap();
            let e = patc("aarch64-none", &src, &out, &[]).expect_err(name);
            wrong += &format!("{}\n", e);
            if !e.contains("does not support") {
                continue; // the checker's: this main does not declare the error
            }
            let lines: Vec<&str> = e.lines().collect();
            assert_eq!(lines.len(), uses.len(), "{}: {}", name, e);
            for (l, (at, what)) in lines.iter().zip(*uses) {
                assert!(l.contains(&format!("{}.pat:{}:", name, first + at)) && l.contains(&format!("the aarch64-none target does not support {}", what)) && l.ends_with(": it has no operating system"), "{}: `{}` at line {} of main, not: {}", name, what, at, l);
                assert!(!l.split("error: ").last().unwrap().contains("pat_"), "{}: a runtime symbol in {}", name, l);
            }
            wrong.clear();
            break;
        }
        assert!(wrong.is_empty(), "{}: not refused for its use: {}", name, wrong);
    }

    // a generator is refused where it yields
    let src = dir.0.join("gen.pat");
    std::fs::write(&src, "\"\"\"Refused.\"\"\"\n\ndef two() -> Iterator[int]:\n    \"\"\"Two.\n\n    returns: them.\n    \"\"\"\n    yield 1\n    yield 2\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var g = two()\n    print(g.next())\n").unwrap();
    let e = patc("aarch64-none", &src, &dir.0.join("gen.a"), &[]).unwrap_err();
    assert!(e.contains("gen.pat:8:") && e.contains("generators (`yield`)"), "{}", e);
}

/// What the target has: a program's use of std's portable modules, of its
/// own extern functions, and code that is not reached.
#[test]
fn what_the_target_has_is_accepted() {
    let dir = Dir::new("accepted");
    let src = dir.0.join("ok.pat");
    std::fs::write(
        &src,
        "\"\"\"Accepted.\"\"\"\n\nfrom std.json import json_loads, json_dumps\nfrom std.math import sin, erfinv\nfrom std.array import ndarray\n\nextern \"C\":\n    fn uart_put(c: int)\n\ndef unused():\n    \"\"\"Not called.\"\"\"\n    print(argv())\n\ndef main() -> none throws ValueError:\n    \"\"\"Run.\n\n    throws ValueError: not JSON.\n    \"\"\"\n    print(json_dumps(json_loads(\"[1, 2.5]\")), sin(1.0), erfinv(0.3), ndarray([1.0, 2.0]).sum())\n    unsafe:\n        uart_put(65)\n",
    )
    .unwrap();
    let out = dir.0.join("ok.o");
    patc("aarch64-none", &src, &out, &[]).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    let (defined, undefined) = read_object("ok.o", &bytes, object::Architecture::Aarch64);
    assert!(undefined.contains("uart_put") && defined.contains("pat_main"));
}

#[test]
fn an_output_the_target_does_not_write_is_refused() {
    let dir = Dir::new("outputs");
    let src = dir.0.join("p.pat");
    std::fs::write(&src, "\"\"\"One.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n").unwrap();
    let e = patc("aarch64-none", &src, &dir.0.join("p"), &[]).unwrap_err();
    assert!(e.contains("writes a static library (`-o"), "{}", e);
    for more in [&["--lib"][..], &["--pymodule"], &["--link", "m"]] {
        let e = patc("aarch64-none", &src, &dir.0.join("p.a"), more).unwrap_err();
        assert!(e.contains("links nothing"), "{:?}: {}", more, e);
    }
    let e = patc("riscv64-none", &src, &dir.0.join("p.a"), &[]).unwrap_err();
    assert!(e.contains("unknown target") && e.contains("aarch64-none, x86_64-none; a program of edios: aarch64-edios)"), "{}", e);
}

/// support.c's conversions, float functions and functions on text and
/// bytes against the host's C library; on AArch64 the functions written
/// for a processor without the rounding instructions too.
#[test]
fn the_support_functions_answer_as_the_hosts() {
    let dir = Dir::new("libc");
    // (the C library's functions that the runtime has there)
    let as_the_runtime: &[&str] = if cfg!(windows) { &["-D__USE_MINGW_ANSI_STDIO=1"] } else { &[] };
    for soft in [&[][..], &["-DPAT_SOFT_FLOAT_FUNCTIONS"]] {
        let (obj, bin) = (dir.0.join("support.o"), dir.0.join("compare"));
        run(freestanding_cc(&cc())
            .args(soft)
            .arg(format!("-DPAT_SUPPORT_NAMES=\"{}\"", root().join("tests/data/freestanding_names.h").display()))
            .arg("-c")
            .arg(root().join("runtime/c/freestanding/support.c"))
            .arg("-o")
            .arg(&obj));
        // -ffp-contract=off: the comparison's own products stay products
        run(Command::new(cc()).args(["-O1", "-fno-builtin", "-ffp-contract=off", "-w", "-DCASES=300000"]).args(as_the_runtime).arg(root().join("tests/data/freestanding_support.c")).arg(&obj).arg("-o").arg(&bin).arg("-lm"));
        let text = run(&mut Command::new(&bin));
        let n: u64 = text.split(' ').next().unwrap().parse().unwrap();
        assert!(n > 5_000_000, "{}", text);
    }
}

/// A panic asks for no memory for its text, which is whole up to 1023
/// bytes: `malloc` may be what panics. And a constant message is the bytes
/// themselves, not the str that the initialization makes.
#[test]
fn a_panic_allocates_nothing() {
    let dir = Dir::new("panic");
    let bin = dir.0.join("panic");
    // (what the panic does not reach is left out, with what it calls)
    let unused = match std::env::consts::OS {
        "macos" => "-Wl,-dead_strip",
        // (lld asks for every name of an object there, reached or not)
        "windows" => "-Wl,--gc-sections,-Xlink=-force:unresolved",
        _ => "-Wl,--gc-sections",
    };
    run(freestanding_cc(&cc()).args(["-ffunction-sections", "-fdata-sections"]).arg(root().join("tests/data/freestanding_panic.c")).arg(unused).arg("-o").arg(&bin));
    for (asked, whole) in [("5", 5), ("1023", 1023), ("1024", 1023), ("2999", 1023)] {
        let head = if whole == 5 { "abcde" } else { "abcdefghijkl" };
        assert_eq!(run(Command::new(&bin).arg(asked)), format!("0 {} {}{}", whole, head, if cfg!(windows) { "\r\n" } else { "\n" }));
    }
    let src = "\"\"\"P.\"\"\"\n\nexport def check(n: int) -> int:\n    \"\"\"P.\"\"\"\n    assert n > 0\n    assert n > 1, \"one\"\n    if n == 2:\n        panic(\"two\")\n    return n\n";
    let file = dir.0.join("check.pat");
    std::fs::write(&file, src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let object = dir.0.join("check.o");
        patc(target, &file, &object, &[]).unwrap();
        let bytes = std::fs::read(&object).unwrap();
        let (_, undefined) = read_object("check.o", &bytes, if target == "aarch64-none" { object::Architecture::Aarch64 } else { object::Architecture::X86_64 });
        assert!(undefined.contains("pat_panic_msg") && !undefined.contains("pat_panic_obj") && !undefined.contains("pat_str_lit"), "{}: {:?}", target, undefined);
    }
}

/// A compiler's command with the flags every source of the target has.
fn freestanding_cc(cc: &str) -> Command {
    let mut c = Command::new(cc);
    c.args(["-O2", "-ffreestanding", "-fno-builtin", "-fno-math-errno", "-DPAT_FREESTANDING", "-w", "-I"]).arg(root().join("runtime/c/freestanding"));
    c
}

fn run(c: &mut Command) -> String {
    let o = c.output().unwrap_or_else(|e| panic!("{:?}: {}", c, e));
    assert!(o.status.success(), "{:?}:\n{}{}", c, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).to_string()
}

fn cc() -> String {
    patc::codegen::host_cc()
}

/// A compiler that reads LLVM IR: `cc`, else `clang`.
fn clang() -> String {
    [cc(), "clang".to_string()]
        .into_iter()
        .find(|c| Command::new(c).arg("--version").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("clang")))
        .expect("no clang here")
}

/// math.c (`**` among them), erfinv.c and CORE-MATH compiled with this
/// target's headers give the bits the host's build of them gives.
#[test]
fn the_float_functions_are_the_hosted_ones_bit_for_bit() {
    let dir = Dir::new("math");
    let mut sources = vec![root().join("runtime/c/math.c"), root().join("runtime/c/erfinv.c")];
    let mut dirs = vec![root().join("runtime/vendor/core-math/src")];
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "c") {
                sources.push(p);
            }
        }
    }
    assert!(sources.len() > 40, "{} sources", sources.len());
    let mut hosted = Command::new(cc());
    hosted.args(["-O2", "-w"]);
    // (the C library of Windows has no `roundeven`)
    let of_windows = cfg!(windows).then(|| root().join("runtime/c/win_math.c"));
    let mut texts = Vec::new();
    for (name, mut c) in [("hosted", hosted), ("freestanding", freestanding_cc(&cc()))] {
        let d = dir.0.join(name);
        std::fs::create_dir_all(&d).unwrap();
        run(c.current_dir(&d).arg("-c").args(&sources));
        let objects: Vec<PathBuf> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(objects.len(), sources.len());
        run(Command::new(cc()).args(["-O1", "-w", "-DCASES=40000"]).arg(root().join("tests/data/freestanding_math.c")).args(of_windows.clone()).args(objects).arg("-o").arg(d.join("print")).arg("-lm"));
        texts.push(run(&mut Command::new(d.join("print"))));
    }
    assert_eq!(texts[0].lines().count(), 53, "{}", texts[0]);
    assert_eq!(texts[0], texts[1]);
}

/// A kernel's own definitions, in a section of theirs.
const KERNEL: &str = r#"
typedef unsigned long size_t;
#define OWN __attribute__((section(".own"), used))
OWN void *memcpy(void *to, const void *from, size_t n) { char *d = to; const char *s = from; while (n--) *d++ = *s++; return to; }
OWN size_t strlen(const char *s) { size_t n = 0; while (s[n]) n++; return n; }
OWN int snprintf(char *to, size_t n, const char *f, ...) { if (n) *to = 0; return 0; }
OWN double strtod(const char *s, char **end) { return 0; }
OWN size_t pat_usable_size(void *p) { return 0; }
OWN void pat_core_lock(void) {}
OWN void pat_core_unlock(void) {}
OWN void pat_ext_drop(void *b) {}
OWN void pat_ext_display(void *b, void *to) {}
OWN void *pat_ext_method(void *b, const char *name, void *args) { return 0; }
OWN int pat_ext_is_iterator(void *b) { return 0; }
OWN void *pat_ext_next(void *b) { return 0; }
void *malloc(size_t n) { return 0; }
void *calloc(size_t n, size_t m) { return 0; }
void *realloc(void *p, size_t n) { return 0; }
void free(void *p) {}
void pat_console_write(long long which, const char *b, long long n) {}
_Noreturn void pat_exit_now(long long code) { for (;;) ; }
_Noreturn void pat_panic_end(char *text) { for (;;) ; }
long long pat_start(void);
void _start(void) { pat_exit_now(pat_start()); }
"#;

/// `ld.lld`, on the PATH or in Homebrew's directory.
fn lld() -> Option<String> {
    ["ld.lld", "/opt/homebrew/bin/ld.lld", "/usr/local/bin/ld.lld"].into_iter().find(|l| Command::new(l).arg("--version").output().is_ok_and(|o| o.status.success())).map(String::from)
}

/// Every definition of support.c gives way to the kernel's: it is weak, its
/// calls inside support.c go through the symbol, and a program linked with
/// a kernel's own has those and no copy of the library's.
#[test]
fn the_kernels_definitions_replace_the_librarys() {
    let dir = Dir::new("replace");
    let (src, kernel) = (dir.0.join("prog.pat"), dir.0.join("kernel.c"));
    std::fs::write(&src, PROGRAM).unwrap();
    std::fs::write(&kernel, KERNEL).unwrap();
    let own: Vec<&str> = KERNEL.lines().filter(|l| l.starts_with("OWN")).map(|l| l.split('(').next().unwrap().rsplit([' ', '*']).next().unwrap()).collect();
    assert_eq!(own.len(), 12);
    for target in ["aarch64-none", "x86_64-none"] {
        let lib = dir.0.join(format!("{}.a", target));
        patc(target, &src, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (members, _) = read_archive(&bytes);
        let support = object::File::parse(members.iter().find(|(n, _)| n == "support.o").unwrap().1).unwrap();
        let mut calls = BTreeSet::new();
        for s in support.symbols().filter(|s| s.is_global() && s.is_definition()) {
            assert!(s.is_weak(), "{}: support.c's {} is not weak", target, s.name().unwrap());
        }
        // a call bound at compile time would name a section, or nothing
        for s in support.sections().filter(|s| s.name().unwrap().starts_with(".text")) {
            for (_, r) in s.relocations() {
                let object::RelocationTarget::Symbol(i) = r.target() else { continue };
                let to = support.symbol_by_index(i).unwrap();
                calls.insert((s.name().unwrap().to_string(), to.name().unwrap().to_string()));
                if to.kind() == object::SymbolKind::Section {
                    let named = support.section_by_index(to.section_index().unwrap()).unwrap().name().unwrap();
                    assert!(!own.iter().any(|f| named == format!(".text.{}", f)), "{}: {} calls {} past its symbol", target, s.name().unwrap(), named);
                }
            }
        }
        for (from, to) in [("strdup", "strlen"), ("strdup", "memcpy"), ("bcmp", "memcmp"), ("strstr", "strncmp")] {
            assert!(calls.contains(&(format!(".text.{}", from), to.to_string())), "{}: {} does not call {} by its name", target, from, to);
        }

        let Some(ld) = lld() else {
            eprintln!("no ld.lld here: the link is not checked");
            continue;
        };
        let (obj, out, map) = (dir.0.join("kernel.o"), dir.0.join("kernel.elf"), dir.0.join("kernel.map"));
        let clang = [cc(), "clang".to_string()].into_iter().find(|c| {
            Command::new(c).args([&format!("--target={}-elf", target), "-O2", "-ffreestanding", "-fno-builtin", "-w", "-c"]).arg(&kernel).arg("-o").arg(&obj).output().is_ok_and(|o| o.status.success())
        });
        assert!(clang.is_some(), "no clang here compiles for {}", target);
        // both orders: the kernel before the library and after it
        for order in [[&obj, &lib], [&lib, &obj]] {
            run(Command::new(&ld).arg("--gc-sections").args(["-u", "pat_start"]).args(order).arg("-Map").arg(&map).arg("-o").arg(&out));
            let image = std::fs::read(&out).unwrap();
            let image = object::File::parse(&*image).unwrap();
            for f in &own {
                let found: Vec<_> = image.symbols().filter(|s| s.name() == Ok(f)).collect();
                assert_eq!(found.len(), 1, "{}: {}", target, f);
                let section = image.section_by_index(found[0].section_index().unwrap()).unwrap();
                assert_eq!(section.name(), Ok(".own"), "{}: {} is not the kernel's", target, f);
            }
            // of the library's own, no code in the image; of the others, some
            let map = std::fs::read_to_string(&map).unwrap();
            assert!(map.contains("support.o):(.text.memset)"), "{}", target);
            for f in &own {
                assert!(!map.contains(&format!("support.o):(.text.{})", f)), "{}: the library's {} is in the image too", target, f);
            }
        }
    }
}

/// The accesses of memory outside the stack in a function of an AArch64
/// object: (is a load, its width in bytes), an `ldp`'s two as (_, 0).
fn accesses(object: &[u8], function: &str) -> Vec<(bool, u32)> {
    let f = object::File::parse(object).unwrap();
    let s = f.symbols().find(|s| s.name() == Ok(function) && s.is_definition()).unwrap_or_else(|| panic!("no {}", function));
    let code = f.section_by_index(s.section_index().unwrap()).unwrap().data().unwrap();
    let code = &code[s.address() as usize..(s.address() + s.size()) as usize];
    let mut out = Vec::new();
    for w in code.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())) {
        if (w >> 5) & 31 == 31 {
            continue; // the stack's
        }
        let load = (w >> 22) & 3 != 0;
        if matches!(w & 0x3b00_0000, 0x3900_0000 | 0x3800_0000) {
            out.push((load, 1 << (w >> 30)));
        } else if w & 0x3a00_0000 == 0x2800_0000 {
            out.push((load, 0)); // a pair of registers
        }
    }
    out
}

/// `p[i]` and `p[i] = v` of a `ptr[T]` are one instruction of T's width at
/// an address known only at run time: whole when a part of the value is
/// used, apart from the neighbour's.
#[test]
fn an_access_through_a_pointer_is_one_of_its_width() {
    let dir = Dir::new("width");
    let types = [("uint8", 1), ("int8", 1), ("uint16", 2), ("int16", 2), ("uint32", 4), ("int32", 4), ("uint64", 8), ("int", 8), ("float32", 4), ("float", 8)];
    let mut src = String::from("\"\"\"One access each.\"\"\"\n\nfrom std.ptr import ptr_at\n\n@copy\nclass Pair:\n    \"\"\"Two.\n\n    a: one.\n    b: other.\n    \"\"\"\n    a: int\n    b: float\n");
    for (t, _) in types {
        let float = t.starts_with("float");
        let doc = |what: &str, v: &str, r: &str| format!("    \"\"\"{}.\n\n    at: the address.\n    i: the index.\n{}{}    \"\"\"\n    unsafe:\n        var p: ptr[{}] = ptr_at(at)\n", what, v, r, t);
        let (result, value) = if float { ("float", "float(p[i])") } else { ("int", "int(p[i]) & 1") };
        src += &format!("\nexport def get_{t}(at: int, i: int) -> {result}:\n{}        return {value}\n", doc("Read", "", "    returns: a part of it.\n"));
        src += &format!("\nexport def put_{t}(at: int, i: int, v: {result}) -> none:\n{}        p[i] = {t}(v)\n", doc("Write", "    v: the value.\n", ""));
        src += &format!("\nexport def two_{t}(at: int, i: int) -> none:\n{}        p[i] = {t}(0)\n        p[i + 1] = {t}(0)\n", doc("Write two", "", ""));
    }
    src += "\nexport def field(at: int, i: int) -> int:\n    \"\"\"A field of a value a pointer leads to.\n\n    at: the address.\n    i: the index.\n    returns: the field.\n    \"\"\"\n    unsafe:\n        var p: ptr[Pair] = ptr_at(at)\n        return p[i].a\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n";
    let file = dir.0.join("p.pat");
    std::fs::write(&file, &src).unwrap();
    let obj = dir.0.join("p.o");
    patc("aarch64-none", &file, &obj, &[]).unwrap();
    let bytes = std::fs::read(&obj).unwrap();
    for (t, w) in types {
        // the flag of PAT_DEBUG_PTR, a word of 4 bytes, is read before each
        let flag = |a: &Vec<(bool, u32)>| a.iter().filter(|x| **x == (true, 4)).count();
        let (get, put, two) = (accesses(&bytes, &format!("get_{}", t)), accesses(&bytes, &format!("put_{}", t)), accesses(&bytes, &format!("two_{}", t)));
        let of = |a: &Vec<(bool, u32)>, load: bool| -> Vec<u32> { a.iter().filter(|x| x.0 == load && !(load && x.1 == 4)).map(|x| x.1).collect() };
        if w == 4 {
            assert_eq!((of(&get, true), flag(&get)), (vec![], 2), "get_{}: {:?}", t, get);
        } else {
            assert_eq!((of(&get, true), flag(&get)), (vec![w], 1), "get_{}: {:?}", t, get);
        }
        assert!(of(&get, false).is_empty(), "get_{}: {:?}", t, get);
        assert_eq!((of(&put, false), of(&put, true)), (vec![w], vec![]), "put_{}: {:?}", t, put);
        assert_eq!((of(&two, false), of(&two, true)), (vec![w, w], vec![]), "two_{}: {:?}", t, two);
    }
    // the object's reference, then its field: a word each
    let field = accesses(&bytes, "field");
    assert!(field.iter().all(|x| [(true, 4), (true, 8)].contains(x)) && field.iter().filter(|x| x.1 == 8).count() == 2, "field: {:?}", field);

    // the same in the IR for both processors: no access of unknown
    // alignment wider than a byte, and the pointers' are whole
    let accesses_of = |ll: &Path| -> Vec<String> {
        let text = std::fs::read_to_string(ll).unwrap();
        text.lines().map(str::trim).filter(|l| (l.contains(" = load ") || l.starts_with("store ")) && l.contains(", align ")).map(String::from).collect()
    };
    for target in ["aarch64-none", "x86_64-none"] {
        patc(target, &file, &obj, &[]).unwrap();
        let lines = accesses_of(&dir.0.join("p.o.ll"));
        assert_eq!(lines.iter().filter(|l| l.contains(" monotonic, align ")).count(), 4 * types.len() + 1, "{}", target);
        for l in &lines {
            assert!(!l.contains("align 1") || l.contains(" i8"), "{}: {}", target, l);
        }
    }
    // a hosted build says nothing of alignment
    let host = dir.0.join("host");
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).arg("--release").arg(&file).arg("-o").arg(&host).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let lines = accesses_of(&dir.0.join("host.ll"));
    assert!(lines.len() > 50 && lines.iter().all(|l| l.contains(", align 1") && !l.contains("atomic")));
}

/// What an AArch64 function does with memory and calls, in its code's
/// order: `r4` a load of 4 bytes, `w1` a store of one, `call`; the stack's
/// and the module's own data (at an `adrp`'s address) left out. And whether
/// a branch goes back over the first load.
fn trace(object: &[u8], function: &str) -> (Vec<String>, bool) {
    let f = object::File::parse(object).unwrap();
    let s = f.symbols().find(|s| s.name() == Ok(function) && s.is_definition()).unwrap_or_else(|| panic!("no {}", function));
    let code = f.section_by_index(s.section_index().unwrap()).unwrap().data().unwrap();
    let code = &code[s.address() as usize..(s.address() + s.size()) as usize];
    let (mut out, mut pages, mut first, mut again) = (Vec::new(), BTreeSet::new(), None, false);
    for (at, w) in code.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).enumerate() {
        let (rd, rn) = (w & 31, (w >> 5) & 31);
        if w & 0x9f00_0000 == 0x9000_0000 {
            pages.insert(rd);
            continue;
        }
        if w & 0xfc00_0000 == 0x9400_0000 {
            out.push("call".to_string());
        } else if matches!(w & 0x3b00_0000, 0x3900_0000 | 0x3800_0000) {
            let load = (w >> 22) & 3 != 0;
            if rn != 31 && !pages.contains(&rn) {
                out.push(format!("{}{}", if load { "r" } else { "w" }, 1 << (w >> 30)));
                first = first.or(Some(at as i64));
            }
            if load {
                pages.remove(&rd);
            }
        } else if w & 0x3a00_0000 == 0x2800_0000 && rn != 31 {
            out.push("pair".to_string());
        } else if w & 0x1c00_0000 != 0x1400_0000 && !(w & 0xff80_0000 == 0x9100_0000 && pages.contains(&rn)) {
            // another value in the register (no branch; not the address's
            // low part added)
            pages.remove(&rd);
        }
        // a branch's distance: b, b.cond and cbz, tbz
        let far = |bits: u32, low: u32| ((w >> low) as i64) << (64 - bits) >> (64 - bits);
        let to = match w {
            w if w & 0xfc00_0000 == 0x1400_0000 => Some(far(26, 0)),
            w if w & 0xff00_0000 == 0x5400_0000 || w & 0x7e00_0000 == 0x3400_0000 => Some(far(19, 5)),
            w if w & 0x7e00_0000 == 0x3600_0000 => Some(far(14, 5)),
            _ => None,
        };
        again |= matches!((to, first), (Some(d), Some(l)) if at as i64 + d <= l);
    }
    (out, again)
}

/// The same of an x86-64 function in an assembly text; an access through a
/// register other than the stack's and `rip`.
fn trace_x86(asm: &str, function: &str) -> Vec<String> {
    let body = asm.split(&format!("\n{}:", function)).nth(1).unwrap_or_else(|| panic!("no {}", function));
    let mut out = Vec::new();
    for l in body.lines().map(str::trim).take_while(|l| !l.starts_with(".size") && !l.starts_with(".Lfunc_end")) {
        let (op, args) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let args = args.split('#').next().unwrap().trim();
        if op.starts_with("call") {
            out.push("call".to_string());
        }
        if !args.contains("(%r") || args.contains("(%rip)") || args.contains("(%rsp)") || op.starts_with("lea") {
            continue;
        }
        let width = match op {
            _ if op.starts_with("movzb") || op.starts_with("movsb") => 1,
            _ if op.starts_with("movzw") || op.starts_with("movsw") => 2,
            "movslq" | "movss" | "cvtss2sd" => 4,
            "movsd" => 8,
            _ => match op.chars().last() {
                Some('b') => 1,
                Some('w') => 2,
                Some('l') => 4,
                Some('q') => 8,
                _ => panic!("{}: {}", function, l),
            },
        };
        let store = args.ends_with(')') && op.starts_with("mov");
        out.push(format!("{}{}", if store { "w" } else { "r" }, width));
    }
    out
}

/// `p.read_volatile(i)` and `p.write_volatile(i, v)` are one access each, of
/// T's width, where they are written: none is removed, merged, moved out of
/// a loop or past a C function's call. On both bare targets, in the code,
/// and in a hosted release build, in the IR after LLVM's passes.
#[test]
fn a_volatile_access_is_made_once_where_it_is_written() {
    let dir = Dir::new("volatile");
    let types = [("uint8", 1), ("int8", 1), ("uint16", 2), ("int16", 2), ("uint32", 4), ("int32", 4), ("uint64", 8), ("int", 8), ("float32", 4), ("float", 8), ("ptr[uint8]", 8)];
    let mut src = String::from(
        r#""""Volatile accesses."""

extern "C":
    fn sync() -> none

def old[T](p: ptr[T], v: T) -> T:
    """Exchange.

    p: where.
    v: the new value.
    returns: the old one.
    """
    unsafe:
        x = p.read_volatile(0)
        p.write_volatile(0, v)
        return x

class Port:
    """A device.

    regs: its registers.
    """
    regs: ptr[uint32]

    def put(self, v: uint32):
        """Wait, then write.

        v: what.
        """
        unsafe:
            while self.regs.read_volatile(6) & uint32(32) != uint32(0):
                pass
            self.regs.write_volatile(0, v)
"#,
    );
    let mut want: Vec<(String, Vec<String>)> = Vec::new();
    for (i, (t, w)) in types.iter().enumerate() {
        src += &format!("\nexport def get{i}(p: ptr[{t}], i: int) -> {t}:\n    \"\"\"Read.\n\n    p: where.\n    i: the index.\n    returns: it.\n    \"\"\"\n    unsafe:\n        return p.read_volatile(i)\n");
        src += &format!("\nexport def put{i}(p: ptr[{t}], i: int, v: {t}) -> int:\n    \"\"\"Write.\n\n    p: where.\n    i: the index.\n    v: what.\n    returns: 0.\n    \"\"\"\n    unsafe:\n        p.write_volatile(i, v)\n    return 0\n");
        want.push((format!("get{}", i), vec![format!("r{}", w)]));
        want.push((format!("put{}", i), vec![format!("w{}", w)]));
    }
    // (the function, its statements, the accesses)
    let uses = [
        ("unused", "p.read_volatile(0)\n        return 0", "r4"),
        ("twice", "return int(p.read_volatile(0)) + int(p.read_volatile(0))", "r4 r4"),
        ("same", "p.write_volatile(0, 1)\n        p.write_volatile(0, 1)\n        p.write_volatile(0, 2)\n        return 0", "w4 w4 w4"),
        ("known", "p.write_volatile(0, 7)\n        return int(p.read_volatile(0))", "w4 r4"),
        ("part", "return int(p.read_volatile(1)) & 255", "r4"),
        ("neighbours", "p.write_volatile(0, 0)\n        p.write_volatile(1, 0)\n        return int(p.read_volatile(0)) + int(p.read_volatile(1))", "w4 w4 r4 r4"),
        ("order", "p.write_volatile(0, 1)\n        sync()\n        x = p.read_volatile(1)\n        sync()\n        p.write_volatile(2, x)\n        return 0", "w4 call r4 call w4"),
        ("wait", "while p.read_volatile(0) & uint32(1) == uint32(0):\n            pass\n        return 0", "r4"),
        ("generic", "return int(old(p, uint32(5))) + int(old(p, uint32(6)))", "r4 w4 r4 w4"),
        ("method", "Port(p).put(uint32(65))\n        return 0", "r4 w4"),
        ("copy", "var q: ptr[uint32] = p.offset(8)\n        q.write_volatile(-1, p.read_volatile(-1))\n        return 0", "r4 w4"),
    ];
    for (name, body, accesses) in uses {
        src += &format!("\nexport def {name}(p: ptr[uint32]) -> int:\n    \"\"\"A use.\n\n    p: the registers.\n    returns: a number.\n    \"\"\"\n    unsafe:\n        {body}\n");
        want.push((name.to_string(), accesses.split(' ').map(String::from).collect()));
    }
    src += "\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n";
    let file = dir.0.join("v.pat");
    std::fs::write(&file, &src).unwrap();
    // (`method` makes an object: its own words are read and written too)
    let whole = |name: &str| name != "method";

    let obj = dir.0.join("v.o");
    patc("aarch64-none", &file, &obj, &[]).unwrap();
    let bytes = std::fs::read(&obj).unwrap();
    for (name, accesses) in want.iter().filter(|w| whole(&w.0)) {
        let (did, again) = trace(&bytes, name);
        // (a panic's call, in a block apart, is after the last access)
        let calls = accesses.iter().filter(|a| *a == "call").count();
        let mut seen = 0;
        let did: Vec<String> = did.into_iter().filter(|a| a != "call" || { seen += 1; seen <= calls }).collect();
        assert_eq!(&did, accesses, "{}", name);
        assert_eq!(again, name == "wait", "{}", name);
    }

    patc("x86_64-none", &file, &obj, &[]).unwrap();
    let asm = Command::new(clang()).args(["--target=x86_64-none-elf", "-O3", "-S", "-w", "-o", "-"]).arg(dir.0.join("v.o.ll")).output().unwrap();
    if asm.status.success() {
        let asm = String::from_utf8(asm.stdout).unwrap();
        for (name, accesses) in want.iter().filter(|w| whole(&w.0)) {
            let calls = accesses.iter().filter(|a| *a == "call").count();
            let mut seen = 0;
            let did: Vec<String> = trace_x86(&asm, name).into_iter().filter(|a| a != "call" || { seen += 1; seen <= calls }).collect();
            assert_eq!(&did, accesses, "{} for x86-64", name);
        }
    }

    let host = dir.0.join("host");
    let mut hosted = Command::new(env!("CARGO_BIN_EXE_patc"));
    hosted.arg("--release").arg(&file).arg("-o").arg(&host);
    if cfg!(windows) {
        // (the C library has no `sync` there)
        std::fs::write(dir.0.join("sync.c"), "void sync(void) {}\n").unwrap();
        run(Command::new(cc()).current_dir(&dir.0).args(["-c", "sync.c"]));
        run(Command::new(patc::codegen::host_ar()).current_dir(&dir.0).args(["rcs", "libsync.a", "sync.o"]));
        hosted.current_dir(&dir.0).args(["--link", "sync"]);
    }
    let o = hosted.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let ll = Command::new(clang()).args(["-O3", "-S", "-emit-llvm", "-w", "-o", "-"]).arg(dir.0.join("host.ll")).output().unwrap();
    assert!(ll.status.success(), "{}", String::from_utf8_lossy(&ll.stderr));
    let text = String::from_utf8(ll.stdout).unwrap();
    for (name, accesses) in &want {
        let mut did = Vec::new();
        for l in ir(&text, name).lines() {
            let kind = if l.contains(" load volatile ") { "r" } else if l.contains("store volatile ") { "w" } else if l.contains("@sync(") { "call" } else { continue };
            let ty = l.split(" volatile ").nth(1).map_or("", |t| t.split([' ', ',']).next().unwrap());
            let width = match ty { "" => "", "i8" => "1", "i16" => "2", "i32" | "float" => "4", _ => "8" };
            did.push(format!("{}{}", kind, width));
            assert!(ty.is_empty() || l.contains(&format!("align {}", width)), "{}", l);
        }
        assert_eq!(&did, accesses, "{} in a hosted build", name);
    }
}

/// The functions and data a function of an object refers to (a section's
/// symbol by the section's name).
fn references(object: &[u8], function: &str) -> BTreeSet<String> {
    let f = object::File::parse(object).unwrap();
    let s = f.section_by_name(&format!(".text.{}", function)).unwrap_or_else(|| panic!("no {}", function));
    s.relocations()
        .filter_map(|(_, r)| match r.target() {
            object::RelocationTarget::Symbol(i) => f.symbol_by_index(i).ok(),
            _ => None,
        })
        .map(|s| match (s.name().unwrap(), s.section_index()) {
            ("", Some(i)) => f.section_by_index(i).unwrap().name().unwrap().to_string(),
            (n, _) => n.to_string(),
        })
        .collect()
}

/// An exported function is its body: nothing prepares the runtime, no
/// argument or result is boxed.
#[test]
fn an_export_runs_its_body_alone() {
    let dir = Dir::new("exports");
    let mut src = String::from("\"\"\"Exports.\"\"\"\n\nLIMIT = 4096\nvar count = 7\ncount += 1\n");
    let types = ["int", "float", "bool", "int8", "int16", "int32", "uint8", "uint16", "uint32", "uint64", "float32", "ptr[uint8]", "ptr[float32]"];
    for (i, t) in types.iter().enumerate() {
        src += &format!("\nexport def same{i}(a: {t}, b: {t}) -> {t}:\n    \"\"\"The second.\n\n    a: one.\n    b: other.\n    returns: b.\n    \"\"\"\n    return b\n");
    }
    src += "\nexport def fill(p: ptr[uint16], n: uint64, v: uint16) -> ptr[uint16]:\n    \"\"\"Fill.\n\n    p: where.\n    n: how many.\n    v: with what.\n    returns: the end.\n    \"\"\"\n    unsafe:\n        for i in range(int(n)):\n            p[i] = v\n        return p.offset(int(n))\n";
    src += "\nexport def kmain() -> none:\n    \"\"\"The module's variables.\"\"\"\n    print(LIMIT, count)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    kmain()\n";
    let file = dir.0.join("p.pat");
    std::fs::write(&file, &src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("p.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        for i in 0..types.len() {
            assert_eq!(references(&bytes, &format!("same{}", i)), BTreeSet::new(), "{} for {}", types[i], target);
        }
        // the null check, the panics, `range`'s; no box and no init
        for s in references(&bytes, "fill") {
            assert!(["pat_ptr_dbg", "pat_panic_msg", "pat_int_overflow", "pat_range_check_step", ""].contains(&s.as_str()) || s.starts_with("pat_str_") || s.starts_with(".") || s.starts_with("fill"), "{} for {}", s, target);
        }
        // the initialization's last part is the top-level statements;
        // `main` is apart
        let text = std::fs::read_to_string(dir.0.join("p.o.ll")).unwrap();
        let body = |f: &str| ir(&text, f);
        assert!(body("pat_top").contains("@pat_g_count") && !body("pat_top").contains("main"));
        assert!(!body("pat_main").contains("@pat_g_count") && !body("pat_main").contains("pat_top"));
        assert!(!text.lines().any(|l| l.contains("call ") && (l.contains("@pat_ensure_init(") || l.contains("@pat_export_leave("))));
    }
}

/// The body of a function in the IR.
fn ir<'a>(text: &'a str, function: &str) -> &'a str {
    let start = text.split("\ndefine ").find(|d| d.lines().next().unwrap().contains(&format!("@{}(", function))).unwrap_or_else(|| panic!("no {}", function));
    &start[..start.find("\n}").unwrap()]
}

/// A module variable of a scalar type or `ptr[T]` whose declaration is
/// constant is initialised data: a function reads and writes it without a
/// call, and the top-level statements do not store the declared value (they
/// run after `malloc` has changed the allocator's variables). A constant
/// table is read by index, by length and by a loop from its data.
#[test]
fn module_variables_are_initialised_data() {
    let dir = Dir::new("statics");
    let vars = [
        ("int", "K + 1", 4097i64),
        ("int", "K", 4096),
        ("int", "0", 0),
        ("float", "1.5 * 2.0", 3f64.to_bits() as i64),
        ("bool", "K > 1", 1),
        ("char", "'z'", 'z' as i64),
        ("uint8", "uint8(1) << 7", 128),
        ("int16", "-2", -2),
        ("uint32", "7", 7),
        ("uint64", "uint64(1) << 63", i64::MIN),
        ("float32", "0.5", 0.5f64.to_bits() as i64),
        ("ptr[uint32]", "null()", 0),
    ];
    let mut src = String::from("\"\"\"Variables.\"\"\"\n\nK = 1 << 12\nTABLE = [K, K * 2, 7]\nprint(\"first\")\n");
    for (i, (t, v, _)) in vars.iter().enumerate() {
        src += &format!("var v{i}: {t} = {v}\n");
    }
    for (i, (t, _, _)) in vars.iter().enumerate() {
        // (a char crosses the C boundary as its code)
        let (t, read, value) = if *t == "char" { ("int", format!("int(v{})", i), "'a' if x > 0 else 'b'") } else { (*t, format!("v{}", i), "x") };
        src += &format!("\nexport def read{i}() -> {t}:\n    \"\"\"Read.\n\n    returns: it.\n    \"\"\"\n    return {read}\n");
        src += &format!("\nexport def write{i}(x: {t}) -> {t}:\n    \"\"\"Write.\n\n    x: a value.\n    returns: x.\n    \"\"\"\n    v{i} = {value}\n    return x\n");
    }
    src += "\nexport def entry(i: int) -> int:\n    \"\"\"The table.\n\n    i: where.\n    returns: a sum.\n    \"\"\"\n    var n = len(TABLE)\n    for x in TABLE:\n        n ^= x\n    return TABLE[i] ^ n\n";
    src += "\nexport def early() -> int:\n    \"\"\"A constant bound below a call.\n\n    returns: it.\n    \"\"\"\n    return LATE\n\nprint(early())\nLATE = K - 1\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(TABLE)\n";
    let file = dir.0.join("v.pat");
    std::fs::write(&file, &src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("v.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        let text = std::fs::read_to_string(dir.0.join("v.o.ll")).unwrap();
        for (i, (t, v, bits)) in vars.iter().enumerate() {
            let data: String = bits.to_le_bytes().iter().map(|b| format!("\\{:02X}", b)).collect();
            assert!(text.contains(&format!("@pat_g_v{} = internal global [8 x i8] c\"{}\"", i, data)), "{} = {} for {}", t, v, target);
            assert!(!ir(&text, "pat_top").contains(&format!("@pat_g_v{} ", i)), "{} = {} for {}", t, v, target);
            let section = if *bits == 0 { ".bss" } else { ".data" };
            for f in ["read", "write"] {
                let r = references(&bytes, &format!("{}{}", f, i));
                assert!(!r.is_empty() && r.iter().all(|s| s.is_empty() || s.starts_with("pat_g_") || s.starts_with(section) || s.contains("MergedGlobals")), "{}{}: {:?} for {}", f, i, r, target);
            }
            // the section itself (sections of the variable's name)
            let f = object::File::parse(&*bytes).unwrap();
            let own: Vec<_> = f.sections().filter(|s| s.name().unwrap().split('.').any(|p| p == format!("pat_g_v{}", i))).collect();
            assert!(own.iter().all(|s| s.name().unwrap().starts_with(section)), "{} for {}", i, target);
            assert!(*bits == 0 || own.len() == 1, "{} for {}", i, target);
        }
        for s in references(&bytes, "entry") {
            assert!(["pat_panic_msg", "pat_int_overflow", "pat_range_check_step", ""].contains(&s.as_str()) || ["pat_", ".rodata", ".text", "entry"].iter().any(|p| s.starts_with(p)), "{} for {}", s, target);
            assert!(!s.starts_with("pat_g_") && !s.starts_with("pat_global"), "{} for {}", s, target);
        }
        assert_eq!(references(&bytes, "early"), BTreeSet::new(), "{}", target);
    }
}

/// The top level's discards: each constant one is data of its own, a
/// computed one runs, and the program starts.
#[test]
fn each_discard_of_the_top_level_is_its_own_data() {
    let dir = Dir::new("discards");
    let file = dir.0.join("d.pat");
    std::fs::write(&file, "\"\"\"Discards.\"\"\"\n\ndef two() -> int:\n    \"\"\"Two.\n\n    returns: 2.\n    \"\"\"\n    print(\"two\")\n    return 2\n\n_ = 5\n_ = 2.5\n_ = two()\n_ = uint8(7)\n\nexport def last() -> uint8:\n    \"\"\"A function's own.\n\n    returns: a number.\n    \"\"\"\n    _ = uint8(9)\n    return _\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n").unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        patc(target, &file, &dir.0.join("d.o"), &[]).unwrap();
        let text = std::fs::read_to_string(dir.0.join("d.o.ll")).unwrap();
        let data: Vec<&str> = text.lines().filter(|l| l.starts_with("@pat_g__") && l.contains(" global [8 x i8] c\"")).collect();
        for bits in [5i64, 2.5f64.to_bits() as i64, 7] {
            let want: String = bits.to_le_bytes().iter().map(|b| format!("\\{:02X}", b)).collect();
            assert_eq!(data.iter().filter(|l| l.contains(&want)).count(), 1, "{} for {}: {:?}", bits, target, data);
        }
        assert!(ir(&text, "pat_top").contains("@two"), "{}", target);
    }
}

/// Which declarations are the data: the name's first binding, a statement
/// of the module's own, constant. A later one is an assignment; one under
/// an `if` or in a loop, and one of a value that changes, run as written
/// and are read behind their set flag.
#[test]
fn a_declaration_that_is_not_the_one_constant_one_runs() {
    let dir = Dir::new("declarations");
    let file = dir.0.join("d.pat");
    let src = r#""""Declarations."""

var count = 1
count = 2
var again = 3
var again = 4
if count > 1:
    var under = 5
for i in range(2):
    var twice = 6
    twice += i
var computed = count + 1
var copied = count
var later: uint8 = 9
if count > 1:
    later = 10
if count > 5:
    var both = 11
var both = 12

export def total() -> int:
    """All of them.

    returns: their sum.
    """
    count += 1
    return count + again + computed + copied + int(later) + both

def main():
    """Run."""
    print(total())
"#;
    std::fs::write(&file, src).unwrap();
    let obj = dir.0.join("d.o");
    patc("aarch64-none", &file, &obj, &[]).unwrap();
    let text = std::fs::read_to_string(dir.0.join("d.o.ll")).unwrap();
    let top = ir(&text, "pat_top");
    // the constants the statements store, by variable
    let stored = |v: i64| top.lines().any(|l| l.trim_end().ends_with(&format!("= add i64 0, {}", v)));
    for (name, first, size) in [("count", 1, 8), ("again", 3, 8), ("later", 9, 8), ("computed", 0, 16), ("copied", 0, 16), ("both", 0, 16)] {
        let byte = if first == 0 { String::from("\\00") } else { format!("\\{:02X}", first) };
        assert!(text.contains(&format!("@pat_g_{} = internal global [{} x i8] c\"{}", name, size, byte)), "{}", name);
        assert!(top.contains(&format!("@pat_g_{} ", name)), "{} is assigned", name);
        assert!(first < 3 || !stored(first), "{}'s declaration is stored", name);
    }
    for v in [2, 4, 10, 12] {
        assert!(stored(v), "{} is stored", v);
    }
    assert!(!text.contains("@pat_g_under ") && !text.contains("@pat_g_twice "), "a block's own variables");
}

/// A program that exports its allocator, memcpy, memset and console: the
/// library needs what is left of program.txt, and the program's functions
/// are the strong ones.
#[test]
fn an_export_takes_the_place_of_a_runtime_function() {
    let dir = Dir::new("own");
    let src = root().join("tests/data/freestanding_allocator.pat");
    let own = ["malloc", "calloc", "realloc", "free", "memcpy", "memset", "pat_console_write"];
    for (target, machine) in [("aarch64-none", object::Architecture::Aarch64), ("x86_64-none", object::Architecture::X86_64)] {
        let lib = dir.0.join("own.a");
        patc(target, &src, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (mut defined, mut undefined) = (BTreeSet::new(), BTreeSet::new());
        for (name, o) in &read_archive(&bytes).0 {
            let (d, u) = read_object(name, o, machine);
            if name == "prog.o" {
                let f = object::File::parse(*o).unwrap();
                for n in own {
                    assert!(f.symbols().any(|s| s.name() == Ok(n) && s.is_definition() && s.is_global() && !s.is_weak()), "{} for {}", n, target);
                }
            }
            defined.extend(d);
            undefined.extend(u);
        }
        let needed: BTreeSet<String> = undefined.difference(&defined).cloned().collect();
        assert_eq!(needed, ["pat_exit_now", "pat_panic_end"].map(String::from).into(), "{}", target);
        // the initialization has called malloc when it runs the top-level
        // statements: they leave the allocator's variables alone
        let text = std::fs::read_to_string(dir.0.join("own.a.ll")).unwrap();
        assert!(ir(&text, "malloc__pat").contains("@pat_g_heap_next ") && !ir(&text, "pat_top").contains("@pat_g_heap_"), "{}", target);
    }
}

/// An export of a name the runtime calls has the C signature; a name of
/// the runtime's own is refused.
#[test]
fn an_export_the_runtime_calls_has_the_c_signature() {
    let dir = Dir::new("signatures");
    let compile = |def: &str, body: &str| {
        let src = dir.0.join("s.pat");
        std::fs::write(&src, format!("\"\"\"One.\"\"\"\n\nexport def {}:\n    \"\"\"An export.\"\"\"\n    {}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print([1])\n", def, body)).unwrap();
        let _ = std::fs::remove_file(dir.0.join("s.a"));
        patc("aarch64-none", &src, &dir.0.join("s.a"), &[])
    };
    for (def, body) in [
        ("malloc(n: int) -> ptr[uint8]", "return null()"),
        ("malloc(n: uint64) -> ptr[int]", "return null()"),
        ("memset(p: ptr[uint8], c: int32, n: uint64) -> ptr[uint8]", "return p"),
        ("memcmp(a: ptr[uint8], b: ptr[uint8], n: int) -> int32", "return int32(0)"),
        ("floor(x: float) -> float", "return x"),
        ("pat_exit_now(code: int) -> none", "pass"),
        ("read_file(p: ptr[uint8]) -> int", "return 1"),
    ] {
        compile(def, body).unwrap_or_else(|e| panic!("{}: {}", def, e));
    }
    for (def, body, says) in [
        ("malloc(n: int32) -> ptr[uint8]", "return null()", "whose signature is (int or uint64) -> ptr[T]"),
        ("malloc(n: int) -> int", "return n", "whose signature is (int or uint64) -> ptr[T]"),
        ("malloc() -> ptr[uint8]", "return null()", "whose signature is (int or uint64) -> ptr[T]"),
        ("memset(p: ptr[uint8], c: int, n: int) -> ptr[uint8]", "return p", "whose signature is (ptr[T], int32, int or uint64) -> ptr[T]"),
        ("pat_panic_end(text: str) -> none", "pass", "whose signature is (ptr[T]) -> none"),
        ("floorf(x: float) -> float", "return x", "whose signature is (float32) -> float32"),
        ("pat_retain(p: int) -> int", "return p", "which a program does not replace"),
        ("pat_main() -> int", "return 1", "which a program does not replace"),
        ("snprintf(p: ptr[uint8]) -> int32", "return int32(1)", "which a program does not replace"),
    ] {
        let e = compile(def, body).expect_err(def);
        assert!(e.contains("s.pat:3:1: error: export `") && e.contains(says), "{}: {}", def, e);
    }

    // C's callers of a _Noreturn function have nothing after the call: it
    // ends in a trap
    compile("pat_exit_now(code: int) -> none", "pass").unwrap();
    let text = std::fs::read_to_string(dir.0.join("s.a.ll")).unwrap();
    let body = text.split("\ndefine ").find(|d| d.lines().next().unwrap().contains("01pat_exit_now\"")).unwrap();
    let body = &body[..body.find("\n}").unwrap()];
    assert!(body.contains("@llvm.trap()") && !body.contains("ret "), "{}", body);
}

/// A loop that fills or copies memory stays one: LLVM calls no memset or
/// memcpy for it, which may be the function it is in. The program's
/// functions say so themselves: a compile without `-fno-builtin` agrees.
#[test]
fn a_loop_over_memory_calls_no_function_on_memory() {
    let dir = Dir::new("loops");
    let mut src = String::from("\"\"\"Loops.\"\"\"\n");
    let mut names = Vec::new();
    for (k, t, zero) in [("byte", "uint8", "uint8(0)"), ("word", "int", "0"), ("vector", "simd[uint8, 16]", "simd(uint8(0))"), ("wide", "simd[uint64, 4]", "simd(uint64(0))")] {
        let doc = "    \"\"\"A loop.\n\n    p: where.\n    q: from.\n    n: how many.\n    \"\"\"\n    unsafe:\n";
        src += &format!("\nexport def fill_{k}(p: ptr[{t}], q: ptr[{t}], n: int) -> none:\n{doc}        var z: {t} = {zero}\n        for i in range(n):\n            p[i] = z\n");
        src += &format!("\nexport def copy_{k}(p: ptr[{t}], q: ptr[{t}], n: int) -> none:\n{doc}        for i in range(n):\n            p[i] = q[i]\n");
        src += &format!("\nexport def few_{k}(p: ptr[{t}], q: ptr[{t}], n: int) -> none:\n{doc}        var z: {t} = {zero}\n        for i in range(64):\n            p[i] = z\n");
        names.extend([format!("fill_{k}"), format!("copy_{k}"), format!("few_{k}")]);
    }
    src += "\nexport def fill_data(p: ptr[int], n: int) -> none:\n    \"\"\"A loop.\n\n    p: where.\n    n: how many.\n    \"\"\"\n    unsafe:\n        for i in range(n):\n            p.set_data(i, 0)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n";
    names.push("fill_data".into());
    let file = dir.0.join("l.pat");
    std::fs::write(&file, &src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("l.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        for n in &names {
            let refs = references(&bytes, n);
            assert!(!refs.iter().any(|s| s.starts_with("mem") || s == "bzero"), "{} for {}: {:?}", n, target, refs);
        }
        let ll = std::fs::read_to_string(dir.0.join("l.o.ll")).unwrap();
        assert!(ll.lines().any(|l| l.starts_with("attributes #0 = {") && l.contains("\"no-builtins\"")), "{}", target);
        assert!(ll.lines().filter(|l| l.starts_with("define ")).all(|l| l.contains(" #0 {")), "{}", target);
    }
}

/// A constant text's bytes (`encode_utf8("…")`, `embed_bytes("path")`) and
/// characters (`list("…")`) are data that an exported function reads ahead
/// of the initialization: no call of the runtime but a panic's, no global.
#[test]
fn constant_texts_are_tables() {
    let dir = Dir::new("texts");
    std::fs::write(dir.0.join("data.bin"), b"by\0\xff").unwrap();
    let file = dir.0.join("t.pat");
    let src = r#""""A kernel's texts."""

from std.crypto import encode_utf8

NAME = "é😀"
BANNER = encode_utf8("boot\n\0")
OF_NAME = encode_utf8(NAME)
CHARS = list(NAME)
NONE = list("")
FILE = embed_bytes("data.bin")

extern "C":
    fn uart_put(c: uint8) -> int32

export def banner() -> int:
    """The message.

    returns: its length.
    """
    for c in BANNER:
        unsafe:
            uart_put(c)
    return len(BANNER)

export def byte(i: int) -> uint8:
    """One.

    i: where.
    returns: it.
    """
    return OF_NAME[i] if i < len(OF_NAME) else FILE[i - len(OF_NAME)]

export def letter(i: int) -> int:
    """One.

    i: where.
    returns: its code.
    """
    var n = len(NONE)
    for c in NONE:
        n += int(c)
    for c in CHARS:
        n += int(c)
    return n if i == len(CHARS) else int(CHARS[i])

def main():
    """Run."""
    print(banner(), CHARS)
"#;
    std::fs::write(&file, src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("t.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        let text = std::fs::read_to_string(dir.0.join("t.o.ll")).unwrap();
        let data = |b: &[u8]| format!("constant [{} x i8] c\"{}\"", b.len(), b.iter().map(|b| format!("\\{:02X}", b)).collect::<String>());
        let chars: Vec<u8> = "é😀".chars().flat_map(|c| (c as i64).to_le_bytes()).collect();
        for want in [b"boot\n\0".as_slice(), "é😀".as_bytes(), b"by\0\xff", &chars, b""] {
            assert!(text.contains(&data(want)), "{:?} for {}", want, target);
        }
        for f in ["banner", "byte", "letter"] {
            for s in references(&bytes, f) {
                let known = ["pat_panic_msg", "pat_int_overflow", "pat_range_check_step", "uart_put", ""].contains(&s.as_str());
                assert!(known || [".rodata", ".text", f, "pat_table_", "pat_s"].iter().any(|p| s.starts_with(p)), "{} in {} for {}", s, f, target);
            }
        }
    }
}

/// An exported function without a result, and a function of the program's
/// that only statements call, make no `none` and release none. One whose
/// result is used (bound, or called through a value) returns it.
#[test]
fn a_function_without_a_result_makes_no_none() {
    let dir = Dir::new("no_result");
    let file = dir.0.join("n.pat");
    let src = r#""""Functions without a result."""

extern "C":
    fn put(c: int) -> none

var count = 0

def steps(n: int) -> none:
    """Too large a recursion to inline.

    n: how many.
    """
    if n > 3:
        steps(n - 1)
        steps(n - 2)
        return
    unsafe:
        put(n)
        put(n + 1)

def used(n: int) -> none:
    """The same, its result used below.

    n: how many.
    """
    if n > 3:
        used(n - 1)
        used(n - 2)
        return
    unsafe:
        put(n)

export def plain(n: int) -> none:
    """A store and a call.

    n: a number.
    """
    count += 1
    unsafe:
        put(n)

export def walk(n: int) -> none:
    """A recursion through the pat function.

    n: how many.
    """
    if n > 0:
        walk(n - 1)
        steps(n)
        walk(n - 2)

export def early(n: int) -> none:
    """A return ahead of the end.

    n: a number.
    """
    if n > 5:
        return
    plain(n)

def main():
    """Run."""
    plain(3)
    x = used(5)
    f = used
    f(2)
    print(x, count)
    walk(3)
"#;
    std::fs::write(&file, src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("n.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        for f in ["plain", "walk", "early", "walk__pat", "steps$pat"] {
            let r = references(&bytes, f);
            assert!(!r.contains("pat_box_none") && !r.contains("pat_release"), "{} for {}: {:?}", f, target, r);
        }
        assert!(references(&bytes, "used$pat").contains("pat_box_none"), "{}", target);
    }
}

/// `static_alloc` without an operating system: each region is in `.bss`
/// at its alignment, apart from the program's file, and an exported
/// function reaches it by its address in the link, ahead of the
/// initialization, with no call; the declaration stores nothing, a `var`'s
/// included.
#[test]
fn static_memory_is_the_links() {
    let dir = Dir::new("static_memory");
    let file = dir.0.join("s.pat");
    std::fs::write(&file, r#""""A kernel's memory."""
from std.ptr import static_alloc

PAGE = 4096
L1: ptr[uint64] = static_alloc(512, align = PAGE)
var L2: ptr[uint64] = static_alloc(512, align = 1 << 21)
STACK: ptr[uint8] = static_alloc(PAGE * 4, align = 16)
SMALL: ptr[uint8] = static_alloc(3)

export def map(i: int, to: uint64) -> uint64:
    """Before the initialization.

    i: where.
    to: what.
    returns: what was there.
    """
    unsafe:
        was = L1[i]
        L1[i] = to
        L2[i] = to
        return was

export def top() -> ptr[uint8]:
    """The stack's end.

    returns: where.
    """
    unsafe:
        return STACK.offset(PAGE * 4)

export def swap() -> ptr[uint64]:
    """The table changed.

    returns: where it was.
    """
    was = L2
    L2 = L1
    return was

export def small(i: int) -> ptr[uint8]:
    """One.

    i: where.
    returns: its address.
    """
    unsafe:
        return SMALL.offset(i)

def main():
    """Run."""
    print(L1 == L2)
"#).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("s.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        let text = std::fs::read_to_string(dir.0.join("s.o.ll")).unwrap();
        let f = object::File::parse(&*bytes).unwrap();
        let mut regions: Vec<(u64, u64)> = f
            .sections()
            .filter(|s| s.name().unwrap().starts_with(".bss.pat_static_"))
            .map(|s| {
                assert_eq!(s.kind(), object::SectionKind::UninitializedData, "{}", target);
                (s.size(), s.align())
            })
            .collect();
        regions.sort();
        assert_eq!(regions, [(3, 8), (4096, 4096), (4096, 1 << 21), (16384, 16)], "{}", target);
        assert!(!ir(&text, "pat_top").contains("pat_static_") && !ir(&text, "pat_top").contains("store"), "{}", target);
        // the `var`: initialised data, the region's address
        assert!(text.contains("@pat_g_L2 = internal global i64 ptrtoint (ptr @pat_static_1 to i64)"), "{}", target);
        for (function, regions) in [("map", 2), ("top", 1), ("swap", 2), ("small", 1)] {
            let r = references(&bytes, function);
            assert!(r.iter().all(|s| s.is_empty() || s.starts_with(".bss") || s.starts_with("pat_g_") || s.starts_with("pat_static_")), "{} for {}: {:?}", function, target, r);
            assert_eq!(r.iter().filter(|s| s.contains("pat_static_")).count(), regions, "{} for {}: {:?}", function, target, r);
        }
    }
}

/// A `@c_layout` class without an operating system: a field access is one
/// load or store of the field's width at its place, bytes where a packed
/// field may be unaligned, and a copy is `memmove`; none of them needs the
/// runtime, so an exported function makes them before the initialization.
#[test]
fn a_layouts_field_is_one_access() {
    let dir = Dir::new("layout");
    let file = dir.0.join("l.pat");
    let function = |head: &str, body: &str| {
        let given = head[head.find('(').unwrap() + 1..head.rfind(')').unwrap()].split(", ").map(|p| format!("    {}: given.\n", p.split(':').next().unwrap())).collect::<String>();
        let result = if head.ends_with("none") { "" } else { "    returns: a value.\n" };
        format!("\nexport def {}:\n    \"\"\"One.\n\n{}{}    \"\"\"\n    unsafe:\n{}", head, given, result, body.lines().map(|l| format!("        {}\n", l)).collect::<String>())
    };
    let mut src = String::from(
        r#""""A processor's frame."""
from std.ptr import offset_of, ptr_at, size_of, static_alloc

@c_layout
class Frame:
    """What an exception saves.

    x: the registers.
    esr: why.
    level: a word.
    kind: a half word.
    """
    x: array[uint64, 31]
    esr: uint64
    level: uint32
    kind: uint16

@c_layout(packed = true)
class Wire:
    """Packed.

    a: a byte.
    b: a word.
    c: a long one.
    """
    a: uint8
    b: uint32
    c: uint64

@c_layout(packed = true, align = 8)
class Aligned:
    """Packed, at a known alignment.

    a: a long word.
    b: a word.
    """
    a: uint64
    b: uint32

FRAMES: ptr[Frame] = static_alloc(4, align = size_of(Aligned) * 4)
"#,
    );
    // each function, its body, and its accesses on aarch64: (load, width)
    let cases: [(&str, &str, &[(bool, u32)]); 13] = [
        ("read(f: ptr[Frame], i: int) -> uint64", "return f[i].esr", &[(true, 8)]),
        ("low(f: ptr[Frame], i: int) -> int", "return int(f[i].esr) & 1", &[(true, 8)]),
        ("half(f: ptr[Frame], i: int) -> int", "return int(f[i].kind)", &[(true, 2)]),
        ("write(f: ptr[Frame], i: int, v: int) -> none", "f[i].kind = uint16(v)", &[(false, 2)]),
        ("two(f: ptr[Frame]) -> none", "f[0].x[3] = 0\nf[0].x[4] = 0", &[(false, 8), (false, 8)]),
        ("register(f: ptr[Frame], i: int, v: uint64) -> none", "f[0].x[i] = v", &[(false, 8)]),
        ("add(f: ptr[Frame], i: int) -> none", "f[i].kind += 3", &[(true, 2), (false, 2)]),
        ("early(i: int) -> uint64", "return FRAMES[i].esr", &[(true, 8)]),
        ("wire(w: ptr[Wire]) -> none", "w[1].c = w[0].c", &[(true, 1), (true, 1), (true, 1), (true, 1), (true, 1), (true, 1), (true, 1), (true, 1), (false, 1), (false, 1), (false, 1), (false, 1), (false, 1), (false, 1), (false, 1), (false, 1)]),
        ("byte(w: ptr[Wire]) -> uint8", "return w[1].a", &[(true, 1)]),
        ("aligned(w: ptr[Aligned]) -> uint64", "return w[1].a", &[(true, 8)]),
        ("volatile(f: ptr[Frame]) -> uint64", "var esr: ptr[uint64] = ptr_at(f.addr() + offset_of(Frame, \"esr\"))\nesr.write_volatile(0, 1)\nreturn esr.read_volatile(0)", &[(false, 8), (true, 8)]),
        ("copy(w: ptr[Frame]) -> none", "w[1] = w[0]", &[]),
    ];
    for (head, body, _) in cases {
        src += &function(head, body);
    }
    src += "\ndef main():\n    \"\"\"Run.\"\"\"\n    print(size_of(Frame))\n";
    std::fs::write(&file, &src).unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("l.o");
        patc(target, &file, &obj, &[]).unwrap();
        let bytes = std::fs::read(&obj).unwrap();
        for (head, _, want) in &cases {
            let name = &head[..head.find('(').unwrap()];
            // the flag of PAT_DEBUG_PTR, and what reports a null pointer or a
            // conversion's overflow, in place or in a part apart (by the
            // LLVM's version)
            let own = [".bss.pat_ptr_dbg", "pat_ptr_dbg", "pat_panic", "pat_int_overflow", "memmove", ".bss.pat_static_", &format!(".text.unlikely.{}.cold", name)];
            let r = references(&bytes, name);
            assert!(r.iter().all(|s| s.is_empty() || s.starts_with(".rodata") || s.starts_with("pat_static_") || own.iter().any(|o| s.starts_with(o))), "{} for {}: {:?}", name, target, r);
            assert_eq!(r.contains("memmove"), name == "copy", "{} for {}: {:?}", name, target, r);
            if target == "aarch64-none" {
                // (the flag is a word of 4 bytes)
                let found: Vec<(bool, u32)> = accesses(&bytes, name).into_iter().filter(|a| *a != (true, 4)).collect();
                let sorted = |mut v: Vec<(bool, u32)>| {
                    v.sort();
                    v
                };
                assert_eq!(sorted(found), sorted(want.to_vec()), "{}", name);
            }
        }
    }
}

/// A module's pointer assigned in a function, without an operating system:
/// its elements are at the declared width.
#[test]
fn an_assigned_pointer_is_read_at_its_width() {
    let dir = Dir::new("assigned");
    let file = dir.0.join("a.pat");
    std::fs::write(&file, "\"\"\"A buffer.\"\"\"\nfrom std.ptr import alloc, ptr_at\n\nvar g: ptr[uint8] = null()\n\nexport def at(a: int, i: int) -> int:\n    \"\"\"At an address.\n\n    a: the address.\n    i: where.\n    returns: what is there.\n    \"\"\"\n    unsafe:\n        g = ptr_at(a)\n        return int(g[i])\n\nexport def room(i: int) -> int:\n    \"\"\"In new memory.\n\n    i: where.\n    returns: what is there.\n    \"\"\"\n    unsafe:\n        g = alloc(4)\n        return int(g[i])\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(at(0, 0) + room(0))\n").unwrap();
    for target in ["aarch64-none", "x86_64-none"] {
        let obj = dir.0.join("a.o");
        patc(target, &file, &obj, &[]).unwrap();
        if target == "aarch64-none" {
            let bytes = std::fs::read(&obj).unwrap();
            for f in ["at", "room"] {
                assert_eq!(accesses(&bytes, f).iter().filter(|a| **a == (true, 1)).count(), 1, "{}", f);
            }
        }
        let text = std::fs::read_to_string(dir.0.join("a.o.ll")).unwrap();
        for f in ["at", "room"] {
            assert!(ir(&text, &format!("{}__pat", f)).contains("load atomic i8"), "{} for {}", f, target);
        }
    }
}

/// A program that uses one section of runtime/c/freestanding/sections.txt:
/// its name, its import, its main's lines.
const USES: &[(&str, &str, &str)] = &[
    ("args", "", "print(argv())"),
    ("stdin", "", "print(read_line())\nfor line in stdin():\n    print(line)\nflush()"),
    ("files", "", "print(read_file(\"x\"))"),
    ("clock", "from std.time import perf_counter", "print(perf_counter() >= 0.0)"),
    ("date", "from std.time import time_ns, local_utc_offset", "print(time_ns(), local_utc_offset(0))"),
    ("random", "from std.crypto import random_bytes", "print(random_bytes(3))"),
    ("stacks", "def numbers(n: int) -> Iterator[int]:\n    \"\"\"Numbers.\n\n    n: how many.\n    returns: them.\n    \"\"\"\n    for i in range(n):\n        yield i\n", "var g = numbers(3)\nprint(g.next())"),
    ("process", "from std.process import start_process", "match start_process([\"a\", \"b\"], pipes = false):\n    case Ok(q):\n        var p = move q\n        print(p.pid, p.poll(), p.wait())\n    case Err(e):\n        print(e)"),
    ("pipes", "from std.process import start_process, pipe, fdopen, close_fd", "var r, w = pipe().unwrap()\nprint(close_fd(w), fdopen(r).unwrap().read())\nvar p = start_process([\"a\", \"b\"]).unwrap()\nprint(p.send(\"x\"), p.stdout.read(), p.poll(), p.wait())"),
    ("tasks", "from std.future import sleep\n\ndef work(n: int) -> int:\n    \"\"\"Work.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n\n", "var t = spawn work(3)\nblock_on(sleep(0.1))\nprint(t.join())"),
    ("net", CONNECTS, "print(block_on(asks()), listen(\"a\", 3).is_ok())"),
];

/// A program's futures over TCP, a call of each kind.
const CONNECTS: &str = r#"from std.net import connect, listen

async def asks() -> str:
    """Ask.

    returns: the answer.
    """
    try:
        l = listen("a", 0)?
        c = await connect("b", l.port())
        await (await l.accept()).write("x")
        return await c.read(10)
    except IoError as e:
        return e.message()
"#;

/// A program of `main`'s lines.
fn main_of(imports: &str, body: &str) -> String {
    let body: String = body.lines().map(|l| format!("    {}\n", l)).collect();
    format!("\"\"\"One.\"\"\"\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n{}", imports, body)
}

/// The same, whose `main` lets an IoError go.
fn main_that_throws(imports: &str, body: &str) -> String {
    main_of(imports, body).replace("def main():\n    \"\"\"Run.\"\"\"", "def main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: something fails.\n    \"\"\"")
}

/// The files of runtime/vendor/zlib that compress: those in the library of a
/// program that draws a figure.
const ZLIB: &[&str] = &["adler32", "compress", "crc32", "deflate", "trees", "zutil"];
/// The others, which decompress and read and write gzip files.
const ZLIB_READS: &[&str] = &["inffast", "inflate", "inftrees"];
const ZLIB_FILES: &[&str] = &["gzclose", "gzlib", "gzread", "gzwrite"];
/// std.gzip's own: in memory (runtime/c) and its files (its freestanding).
const GZIP: &[&str] = &["gz_deflate", "gz_inflate", "gzfile"];

/// The functions that programs leave undefined for each section of
/// sections.txt, by their linker names; `files` reads with `stdin`'s, tasks
/// have the clock, stacks, and `write` for what they print, `pipes` starts
/// programs and reads, writes and closes, `net` does so too and has tasks.
fn sections() -> std::collections::BTreeMap<String, BTreeSet<String>> {
    let text = std::fs::read_to_string(root().join("runtime/c/freestanding/sections.txt")).unwrap();
    let (mut all, mut at) = (std::collections::BTreeMap::new(), String::new());
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match l.strip_prefix('[') {
            Some(name) => at = name.trim_end_matches(']').to_string(),
            None => {
                all.entry(at.clone()).or_insert_with(BTreeSet::new).insert(format!("pat_sys_{}", l.split('(').next().unwrap()));
            }
        }
    }
    let read = all["stdin"].clone();
    all.get_mut("files").unwrap().extend(read);
    let stands_on: Vec<String> = all["clock"].iter().chain(&all["stacks"]).cloned().chain(["pat_sys_write".to_string()]).collect();
    all.get_mut("tasks").unwrap().extend(stands_on);
    let stands_on: Vec<String> = all["process"].iter().cloned().chain(["read", "write", "close"].map(|f| format!("pat_sys_{}", f))).collect();
    all.get_mut("pipes").unwrap().extend(stands_on);
    let stands_on: Vec<String> = all["tasks"].iter().cloned().chain(["read", "close"].map(|f| format!("pat_sys_{}", f))).collect();
    all.get_mut("net").unwrap().extend(stands_on);
    all
}

/// A library for aarch64-edios leaves undefined program.txt's functions and
/// those of the sections its program uses, each alone, all together, and
/// none; it holds no object of a section it does not use.
#[test]
fn the_edios_library_needs_the_sections_it_uses() {
    let dir = Dir::new("sections");
    let given = sections();
    assert_eq!(given.keys().map(String::as_str).collect::<BTreeSet<_>>(), USES.iter().map(|(n, _, _)| *n).collect());
    let imports: BTreeSet<&str> = USES.iter().map(|(_, i, _)| *i).filter(|i| !i.is_empty()).collect();
    let all_imports = imports.into_iter().collect::<Vec<_>>().join("\n");
    let all_lines = USES.iter().map(|(_, _, b)| *b).collect::<Vec<_>>().join("\n");
    let mut programs: Vec<(Vec<&str>, String)> = USES.iter().map(|(n, i, b)| (vec![*n], main_of(i, b))).collect();
    programs.push((USES.iter().map(|(n, _, _)| *n).collect(), main_of(&all_imports, &all_lines)));
    programs.push((vec![], PROGRAM.to_string()));
    programs.push((vec!["pipes", "tasks"], main_of("from std.process import run_process", "print(run_process([\"a\"], input = \"x\").is_ok())")));
    // (an https:// URL may come: a redirect's; the authorities are a file)
    let sealed = vec!["date", "files", "net", "random"];
    programs.push((sealed.clone(), main_that_throws("from std.http import http_get", "print(block_on(http_get(\"http://a\")))")));
    programs.push((sealed.clone(), main_that_throws("from std.net import tls_connect", "print(block_on(tls_connect(\"a\", 1)))")));
    programs.push((sealed, main_that_throws("from std.net import connect, tls_upgrade", "print(block_on(tls_upgrade(block_on(connect(\"a\", 1)), \"a\")))")));
    // what of std.datetime, std.crypto and std.random asks for nothing, and
    // what does
    programs.push((vec![], main_of("from std.datetime import Date\nfrom std.crypto import sha256_hex\nfrom std.random import chacha8", "print(Date(2024, 2, 29).isoformat(), sha256_hex([]), chacha8(1).next_u32())")));
    programs.push((vec!["date"], main_of("from std.datetime import datetime_now", "print(datetime_now())")));
    programs.push((vec!["random"], main_of("from std.random import os_seed", "print(os_seed())")));
    // each function of std.gzip with its part of zlib
    let (deflates, inflates) = (["adler32", "crc32", "deflate", "gz_deflate", "trees", "zutil"], ["adler32", "crc32", "gz_inflate", "inffast", "inflate", "inftrees", "zutil"]);
    let on_files: Vec<&str> = ZLIB.iter().chain(ZLIB_READS).chain(ZLIB_FILES).copied().chain(["gzfile"]).collect();
    let gzips = [
        (vec![], "from std.gzip import gzip", "print(gzip([uint8(1)]))", &deflates[..]),
        (vec![], "from std.gzip import gunzip", "print(gunzip([uint8(1)]))", &inflates[..]),
        (vec!["files"], "from std.gzip import gz_open", "print(gz_open(\"x\", \"r\").is_ok())", &on_files[..]),
    ];
    programs.extend(gzips.iter().map(|(used, imports, body, _)| (used.clone(), main_of(imports, body))));
    for (used, src) in programs {
        let (file, lib) = (dir.0.join("s.pat"), dir.0.join("s.a"));
        std::fs::write(&file, &src).unwrap();
        patc("aarch64-edios", &file, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (members, index) = read_archive(&bytes);
        let (mut defined, mut undefined, mut places) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for (name, o) in &members {
            let (d, u) = read_object(name, o, object::Architecture::Aarch64);
            places.extend(d.iter().map(|s| (s.clone(), name.clone())));
            defined.extend(d);
            undefined.extend(u);
        }
        let needed: BTreeSet<String> = undefined.difference(&defined).cloned().collect();
        let mut want = listed("program.txt");
        want.extend(used.iter().flat_map(|s| given[*s].clone()));
        assert_eq!(needed, want, "the sections {:?}", used);
        assert_eq!(index.into_iter().collect::<BTreeSet<_>>(), places);
        let holds = |name: &str| members.iter().any(|(m, _)| *m == format!("{}.o", name));
        let tasks = used.contains(&"tasks") || used.contains(&"net");
        for s in given.keys() {
            assert_eq!(holds(s), used.contains(&s.as_str()) || (s == "stacks" && tasks) || (["tasks", "clock"].contains(&s.as_str()) && used.contains(&"net")) || (s == "process" && used.contains(&"pipes")), "{} for {:?}", s, used);
        }
        assert_eq!(holds("pages"), used.contains(&"files") || used.contains(&"pipes"), "{:?}", used);
        assert_eq!(holds("communicate"), src.contains("run_process"), "{:?}", used);
        assert_eq!(holds("http"), src.contains("std.http") || src.contains("tls_"), "{:?}", used);
        for s in ["generator", "context", "setjmp"] {
            assert_eq!(holds(s), used.contains(&"stacks") || tasks, "{} for {:?}", s, used);
        }
        for s in ["pool", "executor", "green"] {
            assert_eq!(holds(s), tasks, "{} for {:?}", s, used);
        }
        let zlib = gzips.iter().find(|(_, imports, _, _)| src.contains(imports)).map_or(&[][..], |g| g.3);
        for s in [ZLIB, ZLIB_READS, ZLIB_FILES, GZIP].concat() {
            assert_eq!(holds(s), zlib.contains(&s), "{} for {}", s, src);
        }
    }
}

/// What edios does not have is refused by its name, without the reason of
/// the targets that have no operating system; those refuse each section.
#[test]
fn what_edios_lacks_is_refused_by_its_name() {
    let dir = Dir::new("edios_refused");
    let (file, lib) = (dir.0.join("r.pat"), dir.0.join("r.a"));
    let refused = |target: &str, imports: &str, line: &str| {
        std::fs::write(&file, main_of(imports, line)).unwrap();
        patc(target, &file, &lib, &[]).expect_err(line)
    };
    for (imports, line, what) in [
        ("import std.process as p", "print(p.getpid())", "std.process (`p.getpid`)"),
        ("", "print(stdin().fileno())", "std.fs"),
        ("", "print(open(\"x\").unwrap().fileno())", "std.fs"),
        ("from std.fs import chmod", "print(chmod(\"x\", 0o600))", "std.fs (`chmod`)"),
        ("from std.fs import file_mode", "print(file_mode(\"x\"))", "std.fs (`file_mode`)"),
        ("from std.fs import is_link", "print(is_link(\"x\"))", "std.fs (`is_link`)"),
        ("from std.fs import lstat", "print(lstat(\"x\"))", "std.fs (`lstat`)"),
        ("from std.fs import realpath", "print(realpath(\"x\"))", "std.fs (`realpath`)"),
        ("from std.fs import getcwd", "print(getcwd())", "std.fs (`getcwd`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], cwd = \"/\", pipes = false).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], env = {\"A\": \"b\"}, pipes = false).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], cwd = \"/\", stdin = stdin(), pipes = false).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], pass_fds = [3], pipes = false).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], cwd = \"/\").is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], env = {\"A\": \"b\"}, pipes = len(\"a\") > 1).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import start_process", "print(start_process([\"ls\"], pass_fds = [3], stdin = stdin()).is_ok())", "std.process (`start_process` with `cwd`, `env` or `pass_fds`)"),
        ("from std.process import run_process", "print(run_process([\"ls\"], cwd = \"/\").is_ok())", "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)"),
        ("from std.process import run_process", "print(run_process([\"ls\"], env = {\"A\": \"b\"}).is_ok())", "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)"),
        ("from std.process import run_process", "print(run_process([\"ls\"], pass_fds = [3]).is_ok())", "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)"),
        ("from std.process import run_process", "print(run_process([\"ls\"], timeout = 1.0).is_ok())", "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)"),
        ("from std.process import run_process", "print(run_process([\"ls\"], timeout = float(len(\"a\"))).is_ok())", "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)"),
        ("from std.process import start_process", "start_process([\"ls\"], pipes = false).unwrap().kill()", "std.process"),
        ("from std.process import start_process", "start_process([\"ls\"], pipes = false).unwrap().interrupt()", "std.process"),
        ("from std.process import start_process", "print(start_process([\"ls\"], pipes = false).unwrap().wait_timeout(1.0))", "std.process"),
        ("from std.process import getpid", "print(getpid())", "std.process (`getpid`)"),
        ("from std.process import env_var", "print(env_var(\"HOME\"))", "std.process (`env_var`)"),
        ("from std.process import read_fd", "print(read_fd(0, 10))", "std.process (`read_fd`)"),
        ("from std.net import listen_unix", "print(listen_unix(\"a\").is_ok())", "std.net (`listen_unix`)"),
        ("from std.net import listen_unix", "print(listen_unix(\"a\", 0o600).is_ok())", "std.net (`listen_unix`)"),
        ("from std.net import tls_listen", "print(tls_listen(\"a\", 1, \"c\", \"k\").is_ok())", "std.net (`tls_listen`)"),
        ("from std.bgzf import bgzf_open", "print(bgzf_open(\"x\").is_ok())", "std.bgzf (`bgzf_open`)"),
        ("from std.bgzf import tabix_open", "print(tabix_open(\"x\").is_ok())", "std.bgzf (`tabix_open`)"),
    ] {
        let e = refused("aarch64-edios", imports, line);
        let e = e.rsplit("/").next().unwrap();
        assert!(e.starts_with("r.pat:7:") && e.contains(&format!("error: the aarch64-edios target does not support {}", what)), "{}: {}", line, e);
        assert!(!e.contains("operating system") && !e.contains("pat_"), "{}: {}", line, e);
    }
    for (imports, line, what) in [
        ("from std.net import connect_unix", "block_on(connect_unix(\"a\"))", "`connect_unix`"),
    ] {
        std::fs::write(&file, main_that_throws(imports, line)).unwrap();
        let e = patc("aarch64-edios", &file, &lib, &[]).unwrap_err();
        assert!(e.contains("r.pat:10:") && e.lines().count() == 1 && e.ends_with(&format!("error: the aarch64-edios target does not support {}", what)), "{}: {}", line, e);
    }
    let uid = CONNECTS.replace("return await c.read(10)", "return str(c.peer_uid().unwrap())");
    let e = refused("aarch64-edios", &uid, "print(block_on(asks()))");
    assert!(e.contains("r.pat:14:") && e.contains("error: the aarch64-edios target does not support std.net"), "{}", e);
    // std.http is there, and std.net's TLS as a client; not as a server
    patc("aarch64-edios", &root().join("examples/async_tasks.pat"), &lib, &[]).unwrap();
    std::fs::remove_file(&lib).unwrap();
    std::fs::write(&file, main_that_throws("from std.http import http_get\nfrom std.net import tls_listen", "print(block_on(http_get(\"https://a\")))\nprint(tls_listen(\"a\", 1, \"c\", \"k\").is_ok())")).unwrap();
    let e = patc("aarch64-edios", &file, &lib, &[]).unwrap_err();
    assert!(e.contains("r.pat:12:") && e.lines().count() == 1 && e.ends_with("std.net (`tls_listen`)"), "{}", e);
    // called, then handed on as a value
    std::fs::write(&file, main_that_throws("from std.net import tls_listen", "print(tls_listen(\"a\", 1, \"c\", \"k\").is_ok())\nvar f = tls_listen")).unwrap();
    let e = patc("aarch64-edios", &file, &lib, &[]).unwrap_err();
    assert!(e.lines().count() == 2 && e.lines().all(|l| l.ends_with("std.net (`tls_listen`)")), "{}", e);
    // tasks, async and std.sync are the systems'
    let work = "from std.sync import Arc\n\ndef work(n: int) -> int:\n    \"\"\"Work.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n\n\nasync def later(n: int) -> int:\n    \"\"\"Work.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n\n";
    for (line, what) in [
        ("var t = spawn work(3)\nprint(t.join())", "tasks and async"),
        ("print(block_on(later(3)))", "tasks and async"),
        ("print(par_map([1, 2], work))", "tasks and async"),
        ("var a = Arc([1, 2])", "std.sync (`Arc`)"),
    ] {
        for target in ["aarch64-none", "x86_64-none"] {
            let e = refused(target, work, line);
            assert!(e.contains(&format!("error: the {} target does not support {}", target, what)) && e.contains(": it has no operating system"), "{}: {}", line, e);
        }
    }
    for target in ["aarch64-none", "x86_64-none"] {
        for (_, imports, body) in USES {
            let e = refused(target, imports, body);
            assert!(e.contains(": it has no operating system"), "{}: {}", body, e);
        }
        std::fs::write(&file, main_that_throws("from std.http import http_get", "print(block_on(http_get(\"a\")))")).unwrap();
        let e = patc(target, &file, &lib, &[]).unwrap_err();
        assert!(e.lines().count() == 1 && e.contains("r.pat:10:") && e.ends_with(": it has no operating system"), "{}", e);
    }
}

/// The address sanitizer, for the programs that `built_for_the_host` makes;
/// None where the compiler comes without it.
fn sanitized(dir: &Path) -> Option<&'static [&'static str]> {
    const FLAGS: &[&str] = &["-fsanitize=address", "-g"];
    let (probe, out) = (dir.join("probe.c"), dir.join("probe"));
    std::fs::write(&probe, "int main(void) { return 0; }\n").unwrap();
    let there = Command::new(clang()).args(FLAGS).arg(&probe).arg("-o").arg(&out).output().is_ok_and(|o| o.status.success());
    if !there {
        eprintln!("no address sanitizer here: the programs are not run under it");
    }
    there.then_some(FLAGS)
}

/// The LLVM IR `ll` that patc wrote for aarch64-edios, compiled for the
/// host into `out`, with `flags` too.
fn object_for_the_host(ll: &Path, out: &Path, flags: &[&str]) {
    // the processor's attributes are the target's
    let text = std::fs::read_to_string(ll).unwrap();
    let mut ir = String::new();
    for l in text.lines().filter(|l| !l.starts_with("target triple")) {
        let kept = l.split(' ').filter(|w| !w.starts_with("\"target-") && !w.starts_with("\"tune-cpu"));
        let attributes = || kept.collect::<Vec<_>>().join(" ").replacen('{', if flags.contains(&"-fsanitize=address") { "{ sanitize_address" } else { "{" }, 1);
        ir += &format!("{}\n", if l.starts_with("attributes") { attributes() } else { l.to_string() });
    }
    let ll = out.with_extension("host.ll");
    // (the library's own strerror, whichever the host's linker prefers; an
    // exported name as the host's C spells it; the memory as the system of
    // freestanding_sections.c gives it)
    std::fs::write(&ll, ir.replace("@strerror(", "@strerror_of_pat(").replace("@malloc(", "@program_malloc(").replace("@calloc(", "@program_calloc(").replace("@realloc(", "@program_realloc(").replace("@\"\\01", "@\"")).unwrap();
    run(Command::new(clang()).args(["-O1", "-w", "-c"]).args(flags).arg(&ll).arg("-o").arg(out));
}

/// A program for aarch64-edios as the host runs it: its LLVM IR and the
/// library's C sources compiled for the host, linked with the platform
/// module tests/data/freestanding_platform.pat, compiled apart, and the
/// system it stands on, tests/data/freestanding_sections.c.
fn for_the_host(dir: &Path, src: &str) -> PathBuf {
    with_c_for_the_host(dir, src, &[])
}

/// The same, and C sources of the test's own, compiled as the library's.
fn with_c_for_the_host(dir: &Path, src: &str, more: &[&str]) -> PathBuf {
    built_for_the_host(dir, src, more, &[])
}

/// The same, everything compiled with `flags` too: those of one directory's
/// first program are every one's.
fn built_for_the_host(dir: &Path, src: &str, more: &[&str], flags: &[&str]) -> PathBuf {
    let (file, lib) = (dir.join("p.pat"), dir.join("p.a"));
    std::fs::write(&file, src).unwrap();
    patc("aarch64-edios", &file, &lib, &[]).unwrap();
    if !dir.join("platform.o").exists() {
        patc("aarch64-edios", &root().join("tests/data/freestanding_platform.pat"), &dir.join("s.o"), &[PLATFORM_FLAG]).unwrap();
    }
    linked_for_the_host(dir, more, flags)
}

/// The host's program of what patc left in `dir`, `p.a.ll` and the platform
/// module's `s.o.ll`.
fn linked_for_the_host(dir: &Path, more: &[&str], flags: &[&str]) -> PathBuf {
    let (bin, platform) = (dir.join("p"), dir.join("platform.o"));
    object_for_the_host(&dir.join("p.a.ll"), &dir.join("prog.o"), flags);
    if !platform.exists() {
        object_for_the_host(&dir.join("s.o.ll"), &platform, flags);
    }
    let c = root().join("runtime/c");
    let mut sources: Vec<PathBuf> = ["core.c", "math.c", "erfinv.c", "context.c", "generator.c", "pool.c", "executor.c", "green.c"].iter().map(|f| c.join(f)).collect();
    let zlib = root().join("runtime/vendor/zlib");
    sources.extend([ZLIB, ZLIB_READS, ZLIB_FILES].concat().iter().map(|f| zlib.join(format!("{}.c", f))));
    sources.extend(["gz_deflate.c", "gz_inflate.c"].iter().map(|f| c.join(f)));
    sources.extend(more.iter().map(|f| root().join("tests/data").join(f)));
    sources.extend(std::fs::read_dir(c.join("freestanding")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "c")));
    let mut dirs = vec![root().join("runtime/vendor/core-math/src")];
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "c") {
                sources.push(p);
            }
        }
    }
    let objects = dir.join("objects");
    if !objects.exists() {
        std::fs::create_dir_all(&objects).unwrap();
        run(freestanding_cc(&clang()).current_dir(&objects).args(["-Dstrerror=strerror_of_pat", "-Dsnprintf=snprintf_of_pat", "-Dfflush=fflush_of_pat", "-Dmalloc=program_malloc", "-Dcalloc=program_calloc", "-Drealloc=program_realloc", "-DZ_PREFIX", "-c", "-I"]).arg(&zlib).args(flags).args(&sources));
    }
    let objects = std::fs::read_dir(&objects).unwrap().map(|e| e.unwrap().path());
    run(Command::new(clang()).args(["-O1", "-w"]).args(flags).arg(root().join("tests/data/freestanding_sections.c")).args([dir.join("prog.o"), platform]).args(objects).arg("-o").arg(&bin).arg("-lm"));
    bin
}

/// What a command prints, given `input`.
fn answer(c: &mut Command, input: &[u8]) -> (String, String, Option<i32>) {
    use std::io::Write;
    use std::process::Stdio;
    let mut p = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut to, bytes) = (p.stdin.take().unwrap(), input.to_vec());
    let writer = std::thread::spawn(move || {
        let _ = to.write_all(&bytes);
    });
    let o = p.wait_with_output().unwrap();
    writer.join().unwrap();
    (String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string(), o.status.code())
}

/// Arguments, standard input and the clock answer as on the host: a line
/// longer than the reader's buffer, one cut anywhere between two reads, a
/// last one without its end, a NUL inside; a failed read is an IoError.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_edios_sections_answer_as_the_hosts() {
    let dir = Dir::new("edios_runs");
    let src = main_of(
        "from std.time import perf_counter",
        "print(argv(), len(argv()))\nprint([read_line().unwrap()])\nvar n = 0\nfor line in stdin():\n    n += 1\n    print(n, len(line), [line] if len(line) < 100 else [line[len(line) - 3:len(line)]])\nprint([read_line().unwrap()], stdin().lines().unwrap())\nvar a = perf_counter()\nprint(perf_counter() >= a)",
    );
    let edios = for_the_host(&dir.0, &src);
    let (file, host) = (dir.0.join("p.pat"), dir.0.join("on_the_host"));
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).arg(&file).arg("-o").arg(&host).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let long = "é".repeat(100_000);
    let inputs = ["", "\n", "one", "one\n", "a\n\nb\r\nc", "h\u{e9}llo \u{1f600}\nn\0ul\0\n\0", &format!("first\n{}xyz\nlast {}", long, long)];
    let arguments: [&[&str]; 4] = [&[], &["a", "", "b c", "\u{e9}"], &[&"x".repeat(5000), "end"], &["", ""]];
    for (i, input) in inputs.iter().enumerate() {
        let args = arguments[i % arguments.len()];
        let want = answer(Command::new(&host).args(args), input.as_bytes());
        assert_eq!(want.2, Some(0), "{:?}", want);
        for most in ["1", "3", "4096", "1000000"] {
            if most == "1" && input.len() > 1000 {
                continue;
            }
            let got = answer(Command::new(&edios).args(args).env("READ_MOST", most), input.as_bytes());
            assert_eq!(got, want, "the input {}, {} bytes a read", i, most);
        }
    }

    let src = main_of(
        "",
        "print(read_line())\nprint(read_line())\nprint(read_line())\nprint(stdin().read())\nprint(stdin().read_line(), stdin().lines(), read_line())\nfor line in stdin():\n    print([line])",
    );
    let edios = for_the_host(&dir.0, &src);
    let failing = |at: &str, errno: &str| answer(Command::new(&edios).env("READ_MOST", "4").env("READ_FAILS_AT", at).env("READ_FAILS", errno), b"one\ntwo");
    let input = |rest: &str| (format!("Ok(one)\n{}", rest), String::new(), Some(0));
    // the third read fails: the error comes, then the text before it
    let third = |text: &str| input(&format!("Err(IoError(\"read stdin: {}\"))\nOk(two)\nOk()\nOk() Ok([]) Ok()\n", text));
    assert_eq!(failing("3", "5"), third("Input/output error (os error 5)"));
    assert_eq!(failing("3", "777"), third("Unknown error (os error 777)"));
    // of a File: the end is read once for each call before
    assert_eq!(failing("5", "5"), input("Ok(two)\nOk()\nErr(IoError(\"Input/output error (os error 5)\"))\nOk() Ok([]) Ok()\n"));
    assert_eq!(failing("6", "13"), input("Ok(two)\nOk()\nOk()\nErr(IoError(\"Permission denied (os error 13)\")) Ok([]) Ok()\n"));
    assert_eq!(failing("7", "5"), input("Ok(two)\nOk()\nOk()\nOk() Err(IoError(\"Input/output error (os error 5)\")) Ok()\n"));
    let (out, err, code) = failing("9", "5");
    assert_eq!((out, code), (input("Ok(two)\nOk()\nOk()\nOk() Ok([]) Ok()\n").0, Some(1)));
    assert_eq!(err, "panic: RuntimeError: Input/output error (os error 5)\n");
}

/// patc's executable of a program, for the host itself.
fn on_the_host(dir: &Path, src: &Path) -> PathBuf {
    let host = dir.join("on_the_host");
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).arg(src).arg("-o").arg(&host).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    host
}

/// Each answer of the system under a program to the call named, in order.
fn calls_of(trace: &str, call: &str) -> Vec<i64> {
    trace.lines().filter_map(|l| l.strip_prefix(call)?.strip_prefix(' ')?.parse().ok()).collect()
}

/// Generators give what they give on the host: tests/data/
/// freestanding_generators.pat (closed early, dropped, never started, one in
/// another, forty at once, thrown at, errors, floats over a switch, a deep
/// recursion on a generator's stack), the example and the skill's. The
/// system is asked for a stack only when none is kept, and has back those
/// that finish past sixteen.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_generators_of_edios_answer_as_the_hosts() {
    let dir = Dir::new("edios_generators");
    let wrap = root().join("skill/pat/examples/09_wrap_generator.pat");
    let text = std::fs::read_to_string(wrap.with_extension("in")).unwrap();
    for (file, input, status) in [(root().join("tests/data/freestanding_generators.pat"), "", 3), (root().join("examples/generators.pat"), "", 0), (wrap, text.as_str(), 0)] {
        let src = std::fs::read_to_string(&file).unwrap();
        // (a file by that name is standard input on the host alone)
        let src = src.replace("open(\"/dev/stdin\", \"r\")?", "stdin()");
        let edios = for_the_host(&dir.0, &src);
        let want = answer(&mut Command::new(on_the_host(&dir.0, &dir.0.join("p.pat"))), input.as_bytes());
        assert_eq!(want.2, Some(status), "{}: {:?}", file.display(), want);
        assert_eq!(answer(&mut Command::new(&edios), input.as_bytes()), want, "{}", file.display());
    }

    // forty that wait at once, twice, then three: forty stacks, of which
    // sixteen are kept
    let numbers = USES.iter().find(|(n, _, _)| *n == "stacks").unwrap().1;
    let body = "for n in [40, 40, 3]:\n    var all = [numbers(1) for i in range(n)]\n    var t = 0\n    for var g in all:\n        t += len(list(g))\n    print(t)\n    var held = [numbers(2) for i in range(n)]\n    for var g in held:\n        g.next()";
    let bin = for_the_host(&dir.0, &main_of(numbers, body));
    let (out, trace, code) = answer(Command::new(&bin).env("TRACE", "1"), b"");
    assert_eq!((out.as_str(), code), ("40\n40\n3\n", Some(0)), "{}", trace);
    let (taken, given) = (calls_of(&trace, "stack"), calls_of(&trace, "unstack"));
    // a list run to its end one generator at a time needs one stack
    assert_eq!(taken, (1..=40).chain(17..=40).collect::<Vec<i64>>(), "{}", trace);
    assert_eq!(given, (16..40).rev().chain((16..40).rev()).collect::<Vec<i64>>(), "{}", trace);
}

/// The end of a program by a panic in a generator, by the error of a
/// generator nobody handles, by no memory for a stack: the message, the
/// status, and the pages of the open files sent before.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_panic_in_a_generator_of_edios_ends_the_program() {
    let dir = Dir::new("edios_gen_panics");
    let here = dir.0.join("here");
    let faults = "def faulty(n: int) -> Iterator[int]:\n    \"\"\"Fails after n numbers.\n\n    n: how many.\n    returns: them.\n    \"\"\"\n    for i in range(n):\n        yield i\n    var xs = [1]\n    print(xs[n])\n\n\
        def outer(n: int) -> Iterator[int]:\n    \"\"\"Around it.\n\n    n: how many.\n    returns: them.\n    \"\"\"\n    var inside = faulty(n)\n    for x in inside:\n        yield x\n\n\
        def keeps() -> Iterator[int]:\n    \"\"\"Yields when it is closed.\n\n    returns: 1, then 2.\n    \"\"\"\n    try:\n        yield 1\n    finally:\n        yield 2\n\n\
        def raises() -> Iterator[int] throws ValueError:\n    \"\"\"An error after a number.\n\n    returns: 1.\n    throws ValueError: then.\n    \"\"\"\n    yield 1\n    raise ValueError(\"after 1\")\n";
    let open = "var f = open(\"f\", \"w\").unwrap()\nprint(f.write(\"kept\"))\n";
    for (body, out) in [
        ("var g = faulty(3)\nfor x in g:\n    print(x)", "0\n1\n2\n"),
        ("var g = outer(1)\nprint(g.next())\nprint(g.next())", "Some(0)\n"),
        ("var g = outer(2)\nprint(list(g))", ""),
        ("var g = keeps()\nprint(g.next())\ng.close()", "Some(1)\n"),
        ("var g = raises()\nfor x in g:\n    print(x)", "1\n"),
    ] {
        let bin = for_the_host(&dir.0, &main_of(faults, &format!("{}{}", open, body)));
        let want = in_a_new_directory(&on_the_host(&dir.0, &dir.0.join("p.pat")), &here, &[], "");
        assert_eq!((want.0.as_str(), want.2), (format!("Ok(none)\n{}", out).as_str(), Some(1)), "{}: {}", body, want.1);
        assert!(want.1.starts_with(if body.contains("raises") { "error: ValueError: after 1" } else { "panic: " }), "{}: {}", body, want.1);
        assert_eq!(in_a_new_directory(&bin, &here, &[], ""), want, "{}", body);
        assert_eq!(std::fs::read_to_string(here.join("f")).unwrap(), "kept", "{}", body);
    }

    // the third stack is refused
    let body = format!("{}var all = [faulty(1) for i in range(3)]\nfor var g in all:\n    print(g.next())", open);
    let bin = for_the_host(&dir.0, &main_of(faults, &body));
    let (out, trace, code) = in_a_new_directory(&bin, &here, &[("STACKS", "2"), ("TRACE", "1")], "");
    assert_eq!((out.as_str(), code), ("Ok(none)\nSome(0)\nSome(0)\n", Some(1)), "{}", trace);
    assert_eq!(calls_of(&trace, "stack"), [1, 2, -12], "{}", trace);
    assert!(trace.contains("stack -12\nwrite 4\nclose 0\npanic: out of memory (coroutine stack)\n"), "{}", trace);
    assert_eq!(std::fs::read_to_string(here.join("f")).unwrap(), "kept");
}

/// Under a boundary (tests/data/freestanding_contexts.c), a panic in a
/// generator ends the generator and goes on in its resumer, up to the
/// boundary, and the program goes on: the jump keeps every register a call
/// keeps, each stack is used again.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_panic_in_a_generator_of_edios_stops_at_a_boundary() {
    let dir = Dir::new("edios_boundary");
    let src = r#""""A panic that stops."""

extern "C":
    fn registers_lost() -> int
    fn under_a_boundary(n: int) -> int

class Held:
    """A value that says when it goes.

    name: its name.
    """
    name: str

    def drop(own self):
        """Say it."""
        print("drop", self.name)

def level(n: int, fails: int) -> Iterator[int]:
    """Generators in one another.

    n: how many below.
    fails: which one panics, none when it is negative.
    returns: numbers.
    """
    var held = Held(f"level {n}")
    yield n
    if n == fails:
        panic(f"level {n} fails")
    if n > 0:
        var below = level(n - 1, fails)
        for x in below:
            yield x

export def step(n: int) -> none:
    """Run levels, the one that fails given.

    n: which, none when it is negative.
    """
    var held = Held("step")
    var g = level(2, n)
    for x in g:
        print("item", x)

def main():
    """Run."""
    unsafe:
        print("lost", registers_lost())
        for n in [-1, 2, 0, -1]:
            var mine = Held("main")
            print("caught", under_a_boundary(n))
    step(1)
"#;
    let bin = with_c_for_the_host(&dir.0, src, &["freestanding_contexts.c"]);
    let (out, trace, code) = answer(Command::new(&bin).env("TRACE", "1"), b"");
    let whole = "item 2\nitem 1\nitem 0\ndrop level 0\ndrop level 1\ndrop level 2\ndrop step\ncaught 0\ndrop main\n";
    let want = format!(
        "lost 0\n{whole}item 2\ndrop level 2\ndrop step\ncaught: level 2 fails\ncaught 1\ndrop main\n\
         item 2\nitem 1\nitem 0\ndrop level 0\ndrop level 1\ndrop level 2\ndrop step\ncaught: level 0 fails\ncaught 1\ndrop main\n{whole}item 2\nitem 1\ndrop level 1\n"
    );
    assert_eq!((out.as_str(), code), (want.as_str(), Some(1)), "{}", trace);
    assert_eq!(calls_of(&trace, "stack"), [1, 2, 3], "{}", trace);
    assert!(calls_of(&trace, "unstack").is_empty() && trace.ends_with("\npanic: level 1 fails\n"), "{}", trace);
}

/// A child of a program of edios: its texts, its number, its status as the
/// system gives it, the errors of its start.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_program_of_edios_starts_others() {
    let dir = Dir::new("edios_starts");
    let body = "print(\"before\")\nvar long = \"x\" * 5000\nfor argv in [[\"bin/a\"], [\"b\", \"7\", \"\", \"c d\"], [\"c\", \"256\"], [\"none\"], [\"odd\"], [\"d\", long], [\"e\\0\"], [\"f\", \"\\0\"]]:\n    match start_process(argv, pipes = false):\n        case Ok(q):\n            var p = move q\n            print(p.pid, p.wait(), p.wait())\n        case Err(e):\n            print(e.message())\nmatch start_process([\"g\"], pipes = false):\n    case Ok(p):\n        p.stdin.close()\n        print(p.stdout.read_line())\n    case Err(e):\n        print(e.message())";
    let bin = for_the_host(&dir.0, &main_of("from std.process import start_process", body));
    let (out, err, code) = answer(&mut Command::new(&bin), b"");
    let want = "before\nbin/a|\n40 0 0\nb|7||c d|\n41 7 7\nc|256|\n42 256 256\nstart none: No such file or directory (os error 2)\nstart odd: Unknown error (os error 777)\nstart d: Argument list too long (os error 7)\n\
        start_process: the program's name holds a NUL\nstart_process: argument 1 holds a NUL\ng|\n";
    assert_eq!((out.as_str(), code), (want, Some(1)), "{}", err);
    assert_eq!(err, "panic: RuntimeError: the process has no pipes (it was started with pipes = false)\n");
    let src = main_of("from std.process import start_process", "var p = start_process([\"g\"], pipes = false).unwrap()\nprint(p.wait())\nprint(p.send(\"a\"))");
    let (out, err, code) = answer(&mut Command::new(for_the_host(&dir.0, &src)), b"");
    assert_eq!((out.as_str(), code), ("g|\n0\n", Some(1)), "{}", err);
    assert_eq!(err, "panic: RuntimeError: the process has no pipes (it was started with pipes = false)\n");
}

/// `poll()` says whether a child of a program of edios ended, without
/// waiting. Its status is asked for until the system gives it, by `poll()`
/// or by `wait()`, and the `Process` has it from then on.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_program_of_edios_asks_whether_a_child_ended() {
    let dir = Dir::new("edios_polls");
    let body = "var a = start_process([\"slow\", \"7\"], pipes = false).unwrap()\nvar b = start_process([\"slow\", \"256\"], pipes = false).unwrap()\n\
        print(a.poll(), b.poll(), a.poll(), a.poll(), a.poll(), a.wait(), a.poll())\nprint(b.wait(), b.poll(), b.wait(), b.poll())\n\
        for argv in [[\"x\"], [\"lost\"]]:\n    var c = start_process(argv, pipes = false).unwrap()\n    print(c.poll(), c.wait(), c.poll())\n    var d = start_process(argv, pipes = false).unwrap()\n    print(d.wait(), d.poll(), d.wait())";
    let bin = for_the_host(&dir.0, &main_of("from std.process import start_process", body));
    let (out, err, code) = answer(Command::new(&bin).env("TRACE", "1"), b"");
    let want = "slow|7|\nslow|256|\nNone None None Some(7) Some(7) 7 Some(7)\n256 Some(256) 256 Some(256)\n\
        x|\nSome(0) 0 Some(0)\nx|\n0 Some(0) 0\nlost|\nSome(-1) -1 Some(-1)\nlost|\n-1 Some(-1) -1\n";
    assert_eq!((out.as_str(), code), (want, Some(0)), "{}", err);
    let calls = "start 40, start 41, poll -4096, poll -4096, poll -4096, poll 7, wait 256, start 42, poll 0, start 43, wait 0, start 44, poll -10, start 45, wait -10";
    assert_eq!(err.lines().collect::<Vec<_>>().join(", "), calls);
}

/// A platform module compiled before a function was in its section: a
/// program that does not reach the function is linked with it when the
/// linker drops what nothing reaches (`--gc-sections`); one that does is
/// refused by the linker, which names it.
#[test]
fn a_program_of_edios_links_without_a_function_it_does_not_reach() {
    let Some(ld) = lld() else {
        eprintln!("no ld.lld here: the link is not checked");
        return;
    };
    let dir = Dir::new("edios_links");
    let (system, obj, out) = (dir.0.join("system.c"), dir.0.join("system.o"), dir.0.join("p.elf"));
    let process = |asks: &str| main_of("from std.process import start_process", &format!("var p = start_process([\"a\"], pipes = false).unwrap()\nprint({})", asks));
    let numbers = USES.iter().find(|(n, _, _)| *n == "stacks").unwrap();
    let (generator, inlined) = (main_of(numbers.1, numbers.2), main_of(numbers.1, "for i in numbers(3):\n    print(i)"));
    let (poll, stacks, ready): (&[&str], &[&str], &[&str]) = (&["pat_sys_poll"], &["pat_sys_stack", "pat_sys_unstack"], &["pat_sys_ready"]);
    let pipe: &[&str] = &["pat_sys_pipe"];
    let (date, random, newer): (&[&str], &[&str], &[&str]) = (&["pat_sys_date"], &["pat_sys_random"], &["pat_sys_date", "pat_sys_random"]);
    let std_process = |body: &str| main_of("from std.process import start_process, run_process, fdopen, pipe", body);
    let shares = "var f = open(\"f\", \"w\").unwrap()\nprint(start_process([\"a\"], pipes = false, stdout = f).unwrap().wait())";
    let alone = main_of("from std.sync import Arc, Mutex, RwLock, Channel, Atomic", "var m = Arc(Mutex(1))\nm.lock().set(2)\nprint(m.lock().get(), RwLock(3).read().get(), Atomic(4))\nvar c = Channel(1)\nc.send(5)\nprint(c.recv(), c)");
    let tasks = USES.iter().find(|(n, _, _)| *n == "tasks").unwrap();
    for (lacks, src, drops, links) in [
        (poll, process("p.wait()"), true, true),
        (poll, process("p.poll()"), true, false),
        (poll, process("p.wait()"), false, false),
        // a platform module older than the sections `date` and `random`
        (newer, process("p.wait()"), false, true),
        (date, main_of("from std.crypto import random_bytes", "print(random_bytes(3))"), false, true),
        (date, main_of("from std.time import local_utc_offset", "print(local_utc_offset(0))"), true, true),
        (date, main_of("from std.datetime import datetime_now", "print(datetime_now())"), true, false),
        (random, main_of("from std.datetime import datetime_now", "print(datetime_now())"), false, true),
        (random, main_of("from std.random import os_seed", "print(os_seed())"), true, false),
        // no generator is made: nothing of theirs is in the library
        (stacks, process("p.poll()"), false, true),
        (stacks, inlined, false, true),
        (stacks, generator.clone(), true, false),
        // no task, no `sleep`: the program waits for nothing but its calls
        (ready, generator, false, true),
        (ready, alone, true, true),
        (ready, main_of(tasks.1, "print((spawn work(3)).join())"), true, false),
        (ready, main_of(tasks.1, "block_on(sleep(0.1))"), true, false),
        // no pipe is made; one that waits for its pipes one by one, and one
        // that waits for the three at once
        (pipe, std_process(shares), false, true),
        (pipe, std_process("print(start_process([\"a\"]).is_ok())"), true, false),
        (pipe, std_process("print(start_process([\"a\"], pipes = len(argv()) > 0).is_ok())"), true, false),
        (pipe, std_process("print(pipe().is_ok())"), true, false),
        (ready, std_process("var r, w = pipe().unwrap()\nprint(fdopen(r).is_ok(), start_process([\"a\"]).unwrap().stdout.read())"), false, true),
        (ready, std_process("print(run_process([\"a\"]).is_ok())"), true, false),
    ] {
        let gives: String = sections().into_values().flatten().collect::<BTreeSet<_>>().iter().filter(|f| !lacks.contains(&f.as_str())).map(|f| format!("long long {}(void) {{ return 0; }}\n", f)).collect();
        std::fs::write(&system, format!("{}{}", KERNEL, gives)).unwrap();
        run(Command::new(clang()).args(["--target=aarch64-none-elf", "-O2", "-ffreestanding", "-fno-builtin", "-w", "-c"]).arg(&system).arg("-o").arg(&obj));
        let (file, lib) = (dir.0.join("p.pat"), dir.0.join("p.a"));
        std::fs::write(&file, &src).unwrap();
        patc("aarch64-edios", &file, &lib, &[]).unwrap();
        let o = Command::new(&ld).args(drops.then_some("--gc-sections")).args(["-u", "pat_start"]).args([&obj, &lib]).arg("-o").arg(&out).output().unwrap();
        let says = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.success(), links, "{}, --gc-sections {}: {}", src, drops, says);
        assert!(links || says.matches("undefined symbol").count() == lacks.len() && lacks.iter().all(|f| says.contains(&format!("undefined symbol: {}\n", f))), "{}", says);
    }
}

/// A file given to a child of a program of edios (tests/data/
/// freestanding_children.pat): it holds what the program wrote before, the
/// child's input starts where the program stopped, and it stays the
/// program's, which goes on in it after the child and closes it once.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_child_of_edios_is_given_files() {
    let dir = Dir::new("edios_gives");
    let children = std::fs::read_to_string(root().join("tests/data/freestanding_children.pat")).unwrap();
    let bin = for_the_host(&dir.0, &children);
    let here = dir.0.join("here");
    let want = |own: &str| {
        format!(
            "3\nOk(none) Err(IoError(\"Bad file descriptor (os error 9)\")) Ok(none) Ok(none)\nstart_process: stderr is a closed file\n[header\na|3|\nfooter\n]\n\
             line 0 line 1\nstart none: No such file or directory (os error 2)\nline 2\n\
             15 Ok(ine 5) 8848 Ok(none) Ok(none) Ok(none)\n[kept\nbefore\ncopy|15|\nline 3\nline 4\nl!x]\n\
             start_process: stdin is a closed file\nstart_process: stdout is not open for writing\nstart_process: stdout is not open for writing\nstart_process: stdin is not open for reading\n\
             a|\nstarted\nOk(none) [a|\n]\n{own}"
        )
    };
    // a pipe does not go back; a file does
    let (out, err, code) = in_a_new_directory(&bin, &here, &[], "one\ntwo\nthree\n");
    assert_eq!((out, code), (want("one\ncopy|4|\n4 Ok(two)\n"), Some(1)), "{}", err);
    assert_eq!(err, "!panic: RuntimeError: the process has no pipe here (start_process was given a file)\n");
    std::fs::write(dir.0.join("input"), "one\ntwo\nthree\n").unwrap();
    let input = std::fs::File::open(dir.0.join("input")).unwrap();
    let o = Command::new(&bin).current_dir(&here).env("READ_MOST", "7").stdin(input).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout), want("one\ncopy|4|\ntwo\n4 Ok(three)\n"));
    let checked = Dir::new("edios_gives_asan");
    if let Some(flags) = sanitized(&checked.0) {
        let bin = built_for_the_host(&checked.0, &children, &[], flags);
        let (out, err, code) = in_a_new_directory(&bin, &here, &[("ASAN_OPTIONS", "detect_leaks=0")], "one\ntwo\nthree\n");
        assert_eq!((out, code), (want("one\ncopy|4|\n4 Ok(two)\n"), Some(1)), "{}", err);
    }
    // the calls: what is written goes first, and a file that is given is
    // closed once; a page the system refuses is an error of its file
    let calls = |body: &str, settings: &[(&str, &str)]| {
        let bin = for_the_host(&dir.0, &main_of("from std.process import start_process", body));
        let (out, err, _) = in_a_new_directory(&bin, &here, &[&[("TRACE", "1")], settings].concat(), "");
        (out, err.lines().collect::<Vec<_>>().join(", "))
    };
    let body = "var f = open(\"f\", \"w\").unwrap()\nf.write(\"a\\nb\")\nvar g = open(\"f\").unwrap()\ng.read_line()\nvar h = open(\"f\").unwrap()\nh.read_line()\nf.write(\"cd\")\n\
        print(start_process([\"p\"], pipes = false, stdin = g, stdout = f).is_ok())\nprint(f.write(\"x\"), f.write(\"x\"), f.close(), f.close())";
    let trace = "open 0, write 3, open 1, read 3, open 2, read 3, write 2, back 0, start 40, write 2, close 0, close 0, close 0";
    assert_eq!(calls(body, &[]), ("true\nOk(none) Ok(none) Ok(none) Ok(none)\n".into(), trace.into()));
    let full = "Err(IoError(\"write: No space left on device (os error 28)\"))";
    let (out, trace) = calls(body, &[("WRITE_FAILS_AT", "2"), ("WRITE_FAILS", "28")]);
    assert_eq!(out, format!("true\n{full} Ok(none) Ok(none) Ok(none)\n"), "{}", trace);
    let (out, trace) = calls(&body.replace("f.write(\"x\"), f.write(\"x\"), ", ""), &[("WRITE_FAILS_AT", "2"), ("WRITE_FAILS", "28")]);
    assert_eq!(out, format!("true\n{full} Ok(none)\n"), "{}", trace);

    // the child's last writes fail: the last to close the file is told, by
    // `close()` and by the end of a `with`; the end of a scope says nothing
    let lost = "No space left on device (os error 28)";
    let start = "print(start_process([\"p\"], pipes = false, stdout = f, stderr = f).unwrap().wait())\n";
    let failing = [("CHILD_FAILS", "28")];
    let (out, trace) = calls(&format!("var f = open(\"f\", \"w\").unwrap()\n{start}print(f.close(), f.close())"), &failing);
    assert_eq!(out, format!("0\nErr(IoError(\"close: {lost}\")) Ok(none)\n"), "{}", trace);
    let (out, trace) = calls(&format!("if true:\n    var f = open(\"f\", \"w\").unwrap()\n    {start}print(\"after\")"), &failing);
    assert_eq!((out.as_str(), calls_of(&trace.replace(", ", "\n"), "close")), ("0\nafter\n", vec![-28]), "{}", trace);
    let (out, trace) = calls(&format!("try:\n    with var f = open(\"f\", \"w\"):\n        {start}except IoError as e:\n    print(e.message())"), &failing);
    assert_eq!(out, format!("0\nclose: {lost}\n"), "{}", trace);
}

/// The text of tests/data/freestanding_pipes.pat.
fn pipes_program() -> String {
    std::fs::read_to_string(root().join("tests/data/freestanding_pipes.pat")).unwrap()
}

/// A program of edios whose children are the host's programs, on the clock
/// of the host; it ends within a minute.
fn with_children(bin: &Path, at: &Path, args: &[&str], settings: &[(&str, &str)]) -> (String, String, Option<i32>) {
    let _ = std::fs::remove_dir_all(at);
    std::fs::create_dir_all(at).unwrap();
    let mut c = Command::new("perl");
    c.args(["-e", "alarm 60; exec @ARGV"]).arg(bin).args(args).current_dir(at);
    c.envs([("CHILDREN", "real"), ("CLOCK", "real"), ("ASAN_OPTIONS", "detect_leaks=0")]).envs(settings.iter().copied());
    answer(&mut c, b"")
}

/// Children on pipes give what they give on the host, whether tasks have them
/// or not and however few bytes a call moves: lines said and answered, much
/// to write and to read on every side, children that do not read or that
/// close their outputs, files for some of the streams, a line of programs, two
/// tasks at the two ends of one. The system closes no number twice and has
/// none left open. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_pipes_of_edios_answer_as_the_hosts() {
    let dir = Dir::new("edios_children");
    let here = dir.0.join("here");
    let edios = for_the_host(&dir.0, &pipes_program());
    let host = on_the_host(&dir.0, &dir.0.join("p.pat"));
    let want = with_children(&host, &here, &[], &[]);
    assert_eq!((want.1.as_str(), want.2), ("", Some(0)), "{}", want.0);
    assert!(want.0.contains("3 300004 [89end\n] 300000 [eeeeee]\n") && want.0.contains("558890\n[0, 0]\n"), "{}", want.0);
    for args in [&[][..], &["tasks"][..]] {
        assert_eq!(with_children(&host, &here, args, &[]), want, "{:?} on the host", args);
        for (reads, writes) in [("1000000", "1000000"), ("100", "4095"), ("4095", "77")] {
            let got = with_children(&edios, &here, args, &[("READ_MOST", reads), ("WRITE_MOST", writes)]);
            assert_eq!(got, want, "{:?}, {} a read, {} a write", args, reads, writes);
        }
    }
    // a stream taken out for a task, a file taken half read or written
    let taken = std::fs::read_to_string(root().join("tests/data/process/take.pat")).unwrap();
    let edios = for_the_host(&dir.0, &taken);
    let host = on_the_host(&dir.0, &dir.0.join("p.pat"));
    let after = with_children(&host, &here, &[], &[]);
    assert!(after.0.starts_with("500 0\n500 true 0\n") && after.0.ends_with("one two\n[, ]\n"), "{:?}", after);
    assert_eq!(with_children(&edios, &here, &[], &[]), after);
    let checked = Dir::new("edios_children_asan");
    let Some(flags) = sanitized(&checked.0) else { return };
    assert_eq!(with_children(&built_for_the_host(&checked.0, &taken, &[], flags), &here, &[], &[]), after, "with the sanitizer");
    let edios = built_for_the_host(&checked.0, &pipes_program(), &[], flags);
    for args in [&[][..], &["tasks"][..]] {
        assert_eq!(with_children(&edios, &here, args, &[]), want, "{:?}, with the sanitizer", args);
    }
}

/// A pipe that is refused, whichever, a start that is refused and no memory:
/// the error, every end that was made closed once (the system says it when
/// one is not) and nothing started.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_start_on_pipes_that_edios_refuses_leaves_nothing_open() {
    let dir = Dir::new("edios_no_pipes");
    let here = dir.0.join("here");
    let imports = "from std.process import close_fd, pipe, run_process, start_process";
    let body = "print(start_process([argv()[0]]).is_ok())\nmatch start_process([argv()[0]]):\n    case Ok(q):\n        var p = move q\n        print(p.wait(), p.stdout.read(), p.stderr.read())\n    case Err(e):\n        print(e.message())\n\
        match run_process([argv()[0], \"3\"], input = \"x\"):\n    case Ok(o):\n        print(o.status, [o.out], [o.err])\n    case Err(e):\n        print(e.message())\n\
        var out = open(\"out\", \"w\").unwrap()\nmatch start_process([argv()[0]], stdout = out):\n    case Ok(p):\n        print(p.stderr.read())\n    case Err(e):\n        print(e.message())\nprint(out.write(\"mine\"), out.close(), [read_file(\"out\").unwrap()])\n\
        match pipe():\n    case Ok(e):\n        print(close_fd(e[0]), close_fd(e[1]))\n    case Err(e):\n        print(e.message())";
    let src = main_of(imports, body);
    let run = |bin: &Path, name: &str, settings: &[(&str, &str)]| {
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        answer(Command::new(bin).arg(name).current_dir(&here).envs([("ASAN_OPTIONS", "detect_leaks=0")]).envs(settings.iter().copied()), b"")
    };
    let checked = Dir::new("edios_no_pipes_asan");
    let mut bins = vec![for_the_host(&dir.0, &src)];
    bins.extend(sanitized(&checked.0).map(|flags| built_for_the_host(&checked.0, &src, &[], flags)));
    for bin in bins {
        let lines = ["true", "0 Ok(a|\n) Ok()", "3 [a|3|\n] []", "Ok()", "Ok(none) Ok(none) [a|\nmine]", "Ok(none) Ok(none)"];
        assert_eq!(run(&bin, "a", &[]), (lines.join("\n") + "\n", String::new(), Some(0)));
        for at in 1..=12 {
            let (out, err, code) = run(&bin, "a", &[("PIPE_FAILS_AT", &at.to_string()), ("PIPE_FAILS", "24"), ("TRACE", "1")]);
            let many = "Too many open files (os error 24)";
            let mut want = lines.map(String::from);
            match at {
                1..=3 => want[0] = "false".into(),
                4..=6 => want[1] = format!("start a: {many}"),
                7..=9 => want[2] = format!("start a: {many}"),
                10..=11 => (want[3], want[4]) = (format!("start a: {many}"), "Ok(none) Ok(none) [mine]".into()),
                _ => want[5] = format!("pipe: {many}"),
            }
            assert_eq!((out, code), (want.join("\n") + "\n", Some(0)), "the pipe {}: {}", at, err);
            assert_eq!(calls_of(&err, "start").len(), if at < 12 { 3 } else { 4 }, "the pipe {}: {}", at, err);
        }
        let none = "start none: No such file or directory (os error 2)";
        let (out, err, code) = run(&bin, "none", &[]);
        assert_eq!((out, err.as_str(), code), (format!("false\n{none}\n{none}\n{none}\nOk(none) Ok(none) [mine]\nOk(none) Ok(none)\n"), "", Some(0)));
    }
    // memory for more and more of it: what is refused is an error of the
    // start, or the end of the program
    let one = main_of(imports, "print(\"starts\")\nmatch start_process([\"a\"]):\n    case Ok(q):\n        var p = move q\n        print(p.stdout.read(), p.wait())\n    case Err(e):\n        print(e.message())");
    let bin = for_the_host(&dir.0, &one);
    let mut said = BTreeSet::new();
    for memory in (4000..60000).step_by(500) {
        let (out, err, code) = run(&bin, "a", &[("MEMORY", &memory.to_string())]);
        assert!(code == Some(0) && err.is_empty() || code == Some(1) && err.contains("out of memory"), "{}: {} {}", memory, out, err);
        if code == Some(0) {
            said.insert(out);
        }
    }
    let want = ["starts\nOk(a|\n) 0\n", "starts\nstart a: Cannot allocate memory (os error 12)\n"].map(String::from);
    assert_eq!(said, BTreeSet::from(want));
}

/// `run_process` waits in one place for its three pipes, with tasks or
/// without; the other tasks go on meanwhile. An error of a read is the
/// run's, and an interrupted wait goes on. A number that is not open is said
/// by its first use.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_run_of_edios_waits_for_its_pipes_at_once() {
    let dir = Dir::new("edios_runs_pipes");
    let here = dir.0.join("here");
    let body = "match run_process([\"cat\"], input = \"abc\"):\n    case Ok(o):\n        print(o.status, o.out)\n    case Err(e):\n        print(e.message())";
    let bin = for_the_host(&dir.0, &main_of("from std.process import run_process", body));
    let (out, trace, code) = with_children(&bin, &here, &[], &[("TRACE", "1")]);
    assert_eq!((out.as_str(), code), ("0 abc\n", Some(0)), "{}", trace);
    assert!(!calls_of(&trace, "ready").is_empty() && calls_of(&trace, "stack").is_empty(), "{}", trace);
    assert_eq!((calls_of(&trace, "pipe").len(), calls_of(&trace, "close").len()), (3, 6), "{}", trace);
    let (out, trace, code) = with_children(&bin, &here, &[], &[("READY_FAILS_AT", "2"), ("READY_FAILS", "4")]);
    assert_eq!((out.as_str(), code), ("0 abc\n", Some(0)), "{}", trace);
    let (out, trace, code) = with_children(&bin, &here, &[], &[("READ_FAILS_AT", "1"), ("READ_FAILS", "5"), ("TRACE", "1")]);
    assert_eq!((out.as_str(), code), ("run cat: Input/output error (os error 5)\n", Some(0)), "{}", trace);
    assert_eq!((calls_of(&trace, "close").len(), calls_of(&trace, "wait").len()), (6, 0), "{}", trace);

    let ticks = "from std.process import run_process\nfrom std.future import sleep, block_on\n\ndef ticks():\n    \"\"\"Say it now and then.\"\"\"\n    for i in range(3):\n        print(\"tick\", i)\n        block_on(sleep(0.01))\n";
    let body = "var t = spawn ticks()\nprint(run_process([\"sh\", \"-c\", \"sleep 0.5; echo late\"]).unwrap().out)\nt.join()";
    let bin = for_the_host(&dir.0, &main_of(ticks, body));
    assert_eq!(with_children(&bin, &here, &[], &[]), ("tick 0\ntick 1\ntick 2\nlate\n\n".into(), String::new(), Some(0)));

    let body = "var f = fdopen(77).unwrap()\nprint(f.read(), f.close(), f.close())\nvar g = fdopen(78, \"w\").unwrap()\nprint(g.write(\"x\"), g.close(), close_fd(79), fdopen(-1).is_ok())";
    let bin = for_the_host(&dir.0, &main_of("from std.process import close_fd, fdopen", body));
    let bad = "Bad file descriptor (os error 9)";
    let want = format!("Err(IoError(\"{bad}\")) Err(IoError(\"close: {bad}\")) Ok(none)\nOk(none) Err(IoError(\"write: {bad}\")) Err(IoError(\"close_fd 79: {bad}\")) false\n");
    assert_eq!(with_children(&bin, &here, &[], &[("CLOSE_ANY", "1")]), (want, String::new(), Some(0)));
}

/// The program at `bin` run in the directory `at`, which is made anew,
/// with the settings of tests/data/freestanding_sections.c.
fn in_a_new_directory(bin: &Path, at: &Path, settings: &[(&str, &str)], input: &str) -> (String, String, Option<i32>) {
    let _ = std::fs::remove_dir_all(at);
    std::fs::create_dir_all(at).unwrap();
    answer(Command::new(bin).current_dir(at).envs(settings.iter().copied()), input.as_bytes())
}

/// Files answer as on the host, errors included, however few bytes or
/// names a call of the system moves.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_files_of_edios_answer_as_the_hosts() {
    let dir = Dir::new("edios_files");
    let file = root().join("tests/data/freestanding_files.pat");
    let edios = for_the_host(&dir.0, &std::fs::read_to_string(&file).unwrap());
    let host = dir.0.join("on_the_host");
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).arg(&file).arg("-o").arg(&host).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (here, input) = (dir.0.join("here"), "from\nthe input");
    let want = in_a_new_directory(&host, &here, &[], input);
    assert_eq!((want.1.as_str(), want.2), ("", Some(0)));
    for (reads, writes) in [("1000000", "1000000"), ("1", "1"), ("7", "4095"), ("4095", "7")] {
        let got = in_a_new_directory(&edios, &here, &[("READ_MOST", reads), ("WRITE_MOST", writes)], input);
        assert_eq!(got, want, "{} a read, {} a write", reads, writes);
    }
}

/// `File.read_bytes` and `File.write_bytes` give what they give on the host
/// (tests/data/io/file_bytes.pat; bytes.pat of tests/data/process, on pipes),
/// however few bytes a call of the system moves; what was read before a read
/// that fails stays for the next call. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_bytes_of_edios_files_are_the_hosts() {
    let (dir, pipes, checked) = (Dir::new("edios_bytes"), Dir::new("edios_pipe_bytes"), Dir::new("edios_bytes_checked"));
    let src = |name: &str| std::fs::read_to_string(root().join("tests/data").join(name)).unwrap();
    let here = dir.0.join("here");
    let run = |bin: &Path, args: &[&str], settings: &[(&str, &str)], input: &[u8]| {
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        let mut c = Command::new("perl");
        c.args(["-e", "alarm 60; exec @ARGV"]).arg(bin).args(args).current_dir(&here);
        answer(c.envs([("CHILDREN", "real"), ("CLOCK", "real"), ("ASAN_OPTIONS", "detect_leaks=0")]).envs(settings.iter().copied()), input)
    };
    let (files, streams, input) = (src("io/file_bytes.pat"), src("process/bytes.pat"), &b"one\nab\0\xff cd\nxy\nend\xfe"[..]);
    let (edios, on_pipes) = (for_the_host(&dir.0, &files), for_the_host(&pipes.0, &streams));
    let want = run(&on_the_host(&dir.0, &dir.0.join("p.pat")), &["1"], &[], b"");
    let want_on_pipes = run(&on_the_host(&pipes.0, &pipes.0.join("p.pat")), &["100"], &[], input);
    assert_eq!((want.1.as_str(), want.2, want_on_pipes.1.as_str(), want_on_pipes.2), ("", Some(0), "", Some(0)));
    for (reads, writes) in [("1000000", "1000000"), ("7", "4095"), ("4095", "7")] {
        let settings = [("READ_MOST", reads), ("WRITE_MOST", writes)];
        assert_eq!(run(&edios, &["1"], &settings, b""), want, "{} a read, {} a write", reads, writes);
        assert_eq!(run(&on_pipes, &["100"], &settings, input), want_on_pipes, "{} a read, {} a write", reads, writes);
    }
    // a read that fails, whichever of the eight it is, loses nothing
    let fails = main_of(
        "from std.fs import read_bytes",
        "write_file(\"f\", \"a\" * 11000 + \"\\n\" + \"b\" * 9000).unwrap()\nvar f = open(\"f\").unwrap()\nvar all: list[uint8] = []\nwhile true:\n    match f.read_bytes(9000 if len(all) == 0 else 4000):\n        case Ok(b):\n            if len(b) == 0:\n                break\n            all.extend(b)\n        case Err(e):\n            print(e.message())\nprint(all == read_bytes(\"f\").unwrap())",
    );
    let says = ("Input/output error (os error 5)\ntrue\n".to_string(), String::new(), Some(0));
    let failing = |bin: &Path| {
        for at in ["1", "2", "3", "4", "5", "6", "7", "8"] {
            assert_eq!(run(bin, &[], &[("READ_MOST", "3000"), ("READ_FAILS_AT", at)], b""), says, "the read {}", at);
        }
    };
    failing(&for_the_host(&dir.0, &fails));
    let body = "var f = open(\"f\", \"w\").unwrap()\nprint(f.write_bytes([uint8(1)] * 9000), f.write_bytes([uint8(2)]), f.close(), f.close())";
    let full = "Err(IoError(\"write: No space left on device (os error 28)\"))";
    assert_eq!(run(&for_the_host(&dir.0, &main_of("", body)), &[], &[("DISK", "5000")], b""), (format!("{full} Ok(none) {full} Ok(none)\n"), String::new(), Some(0)));
    let Some(flags) = sanitized(&checked.0) else { return };
    failing(&built_for_the_host(&checked.0, &fails, &[], flags));
    assert_eq!(run(&built_for_the_host(&checked.0, &files, &[], flags), &["1"], &[("READ_MOST", "4095")], b""), want, "with the sanitizer");
    assert_eq!(run(&built_for_the_host(&checked.0, &streams, &[], flags), &["20"], &[("READ_MOST", "7")], input).0.split_once('\n').unwrap().1, want_on_pipes.0.split_once('\n').unwrap().1, "with the sanitizer");
}

/// What a file holds is sent a page at a time, and before anything else
/// the program asks of the system: another file, a program, its end,
/// whichever end it is.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn what_a_file_of_edios_holds_is_sent() {
    let dir = Dir::new("edios_pages");
    let here = dir.0.join("here");
    let calls = |body: &str| {
        let src = main_of("from std.process import run_process, start_process", body).replace("def main():\n    \"\"\"Run.\"\"\"", "def main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: at its end.\n    \"\"\"");
        let bin = for_the_host(&dir.0, &src);
        let (out, err, code) = in_a_new_directory(&bin, &here, &[("TRACE", "1")], "");
        let files: Vec<String> = err.lines().filter(|l| !l.starts_with("args")).map(String::from).collect();
        (out, files.join(", "), code, std::fs::read_to_string(here.join("f")).unwrap())
    };
    let open = "var f = open(\"f\", \"w\")?\n";
    let small = calls(&format!("{}for i in range(1000):\n    f.write(\"0123456789\")?\nf.close()?", open));
    assert_eq!(small, (String::new(), "open 0, write 4096, write 4096, write 1808, close 0".into(), Some(0), "0123456789".repeat(1000)));
    let large = calls(&format!("{}f.write(\"ab\")?\nf.write(\"x\" * 9000)?\nf.close()?", open));
    assert_eq!(large, (String::new(), "open 0, write 4096, write 4096, write 810, close 0".into(), Some(0), format!("ab{}", "x".repeat(9000))));
    let other = calls(&format!("{}f.write(\"ab\")?\nprint(exists(\"f\"))\nf.write(\"cd\")?\nprint(start_process([\"p\"], pipes = false).is_ok())\nf.close()?", open));
    assert_eq!(other, ("true\np|\ntrue\n".into(), "open 0, write 2, about 0, write 2, start 40, close 0".into(), Some(0), "abcd".into()));
    let piped = calls(&format!("{}f.write(\"ab\")?\nprint(start_process([\"p\"]).is_ok())\nf.write(\"cd\")?\nprint(run_process([\"p\"]).is_ok())\nf.close()?", open));
    let writes: Vec<&str> = piped.1.split(", ").filter(|c| ["write 2", "start 40", "start 41"].contains(c)).collect();
    assert_eq!((piped.0.as_str(), writes, piped.2, piped.3.as_str()), ("true\ntrue\n", vec!["write 2", "start 40", "write 2", "start 41"], Some(0), "abcd"), "{}", piped.1);
    for (end, says, code) in [
        ("exit(3)", "write", 3),
        ("panic(\"over\")", "panic: over", 1),
        ("raise IoError(\"over\")", "error: IoError: over", 1),
        ("var l = [1]\nl.pop()\nprint(l[0])", "panic: IndexError", 1),
    ] {
        let (_, trace, status, text) = calls(&format!("{}f.write(\"kept\")?\n{}", open, end));
        assert_eq!((text.as_str(), status), ("kept", Some(code)), "{}: {}", end, trace);
        assert!(trace.starts_with("open 0") && trace.contains("write 4") && trace.contains(says), "{}: {}", end, trace);
    }
}

/// A write the system refuses is an error of its own file, said once, by
/// the write that sent the bytes, or by the file's next write or its close
/// when another operation did; the file is closed all the same.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_write_that_edios_refuses_is_an_error_of_its_file() {
    let dir = Dir::new("edios_errors");
    let here = dir.0.join("here");
    let body = "print(write_file(\"f\", \"x\" * 9000))\nprint(file_size(\"f\"), write_file(\"g\", \"\"))";
    let bin = for_the_host(&dir.0, &main_of("from std.fs import file_size", body));
    let full = in_a_new_directory(&bin, &here, &[("DISK", "5000")], "");
    assert_eq!(full, ("Err(IoError(\"write f: No space left on device (os error 28)\"))\nOk(5000) Ok(none)\n".into(), String::new(), Some(0)));
    let closing = in_a_new_directory(&bin, &here, &[("CLOSE_FAILS", "5")], "");
    assert_eq!(closing.0, "Err(IoError(\"write f: Input/output error (os error 5)\"))\nOk(9000) Err(IoError(\"write g: Input/output error (os error 5)\"))\n");

    let body = "var a = open(\"a\", \"w\").unwrap()\nvar b = open(\"b\", \"w\").unwrap()\nprint(a.write(\"1\"), b.write(\"2\"))\nprint(read_file(\"b\"), exists(\"a\"))\nprint(b.write(\"3\"), b.close())\nprint(a.write(\"4\"), a.write(\"5\"), a.close())\nprint(read_file(\"a\"), read_file(\"b\"))";
    let bin = for_the_host(&dir.0, &main_of("", body));
    // (the last opened is sent first)
    let late = in_a_new_directory(&bin, &here, &[("WRITE_FAILS_AT", "2"), ("WRITE_FAILS", "30"), ("TRACE", "1")], "");
    let error = "Err(IoError(\"write: Read-only file system (os error 30)\"))";
    assert_eq!(late.0, format!("Ok(none) Ok(none)\nOk(2) true\nOk(none) Ok(none)\n{} Ok(none) Ok(none)\nOk(5) Ok(23)\n", error));
    assert_eq!(late.1.matches("close 0").count(), 5, "{}", late.1);

    let body = "var a = open(\"a\", \"w\").unwrap()\nprint(a.write(\"1\"), exists(\"a\"), a.close(), a.close())\nfor i in range(200):\n    write_file(f\"n{i}\", \"x\").unwrap()\nprint(open(\"n1\", \"w\").unwrap().read(), stdin().write(\"x\"))";
    let bin = for_the_host(&dir.0, &main_of("", body));
    let closed = in_a_new_directory(&bin, &here, &[("WRITE_FAILS_AT", "1")], "");
    assert_eq!(closed.0.lines().next().unwrap(), "Ok(none) true Err(IoError(\"write: Input/output error (os error 5)\")) Ok(none)", "{:?}", closed);
    assert_eq!(closed.0.lines().nth(1).unwrap(), "Err(IoError(\"Bad file descriptor (os error 9)\")) Err(IoError(\"write: Bad file descriptor (os error 9)\"))", "{:?}", closed);
}

/// A read that fails is an error with the system's reason, of a file and
/// of a directory.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_read_that_edios_refuses_is_an_error() {
    let dir = Dir::new("edios_reads");
    let here = dir.0.join("here");
    for (what, says) in [("read_file(\"f\")", "read f"), ("read_bytes(\"f\")", "read f"), ("read_head(\"f\", 9000)", "read f"), ("list_dir(\".\")", "list .")] {
        let bin = for_the_host(&dir.0, &main_of("from std.fs import list_dir, read_bytes, read_head", &format!("write_file(\"f\", \"x\" * 9000).unwrap()\nprint({}, {}.is_ok())", what, what)));
        let got = in_a_new_directory(&bin, &here, &[("READ_FAILS_AT", "2"), ("READ_FAILS", "5"), ("READ_MOST", "2")], "");
        assert_eq!(got, (format!("Err(IoError(\"{}: Input/output error (os error 5)\")) true\n", says), String::new(), Some(0)));
    }
}

/// The memory runs out: what a file holds is sent before the program ends,
/// whether it is a value or a list's room that is refused.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_file_of_edios_is_sent_when_the_memory_runs_out() {
    let dir = Dir::new("edios_memory");
    let here = dir.0.join("here");
    for grows in ["var all: list[list[int]] = []\nfor i in range(100000):\n    all.append([])", "var all: list[int] = []\nfor i in range(1000000):\n    all.append(i)", "var all = \"x\"\nfor i in range(40):\n    all = all + all"] {
        let bin = for_the_host(&dir.0, &main_of("", &format!("var f = open(\"f\", \"w\").unwrap()\nprint(f.write(\"kept\"))\n{}\nprint(len(all))", grows)));
        let (out, err, code) = in_a_new_directory(&bin, &here, &[("MEMORY", "200000"), ("TRACE", "1")], "");
        assert_eq!((out.as_str(), code), ("Ok(none)\n", Some(1)), "{}: {}", grows, err);
        assert!(err.starts_with("open 0\nwrite 4\n") && err.contains("out of memory"), "{}: {}", grows, err);
        assert_eq!(std::fs::read_to_string(here.join("f")).unwrap(), "kept", "{}", grows);
    }
}

/// `makedirs` goes past the parents that exist, which `mkdir` refuses with
/// error 17, and stops at any other error, with its reason.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_parents_of_edios_may_exist() {
    let dir = Dir::new("edios_parents");
    let here = dir.0.join("here");
    let bin = for_the_host(&dir.0, &main_of("from std.fs import is_dir, makedirs, mkdir", "print(mkdir(\"a\"), makedirs(\"a/b//c/\"), is_dir(\"a/b/c\"), is_dir(\"a/b\"))"));
    let calls = |settings: &[(&str, &str)]| {
        let (out, err, code) = in_a_new_directory(&bin, &here, settings, "");
        assert_eq!(code, Some(0), "{}", err);
        (out, err.lines().filter(|l| l.starts_with("mkdir")).map(String::from).collect::<Vec<_>>().join(", "))
    };
    assert_eq!(calls(&[("TRACE", "1")]), ("Ok(none) Ok(none) true true\n".into(), "mkdir 0, mkdir -17, mkdir 0, mkdir 0".into()));
    for (at, made, trace) in [("2", "false false", "mkdir 0, mkdir -28"), ("3", "false false", "mkdir 0, mkdir -17, mkdir -28"), ("4", "false true", "mkdir 0, mkdir -17, mkdir 0, mkdir -28")] {
        let want = format!("Ok(none) Err(IoError(\"makedirs a/b//c/: No space left on device (os error 28)\")) {}\n", made);
        assert_eq!(calls(&[("TRACE", "1"), ("MKDIR_FAILS_AT", at), ("MKDIR_FAILS", "28")]), (want, trace.to_string()));
    }
}

/// A name that holds a NUL is refused before the system is asked, as the
/// interpreter refuses it; the error's text shows it as `\0`.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_name_of_edios_holds_no_nul() {
    let dir = Dir::new("edios_nul");
    let body = "n = \"a\\0b\"\nprint(write_file(n, \"x\"), read_file(n), read_bytes(n), read_head(n, 3), write_bytes(n, [uint8(1)]))\nprint(exists(n), is_dir(n), is_file(n), open(n), open(n, \"w\"))\nprint(mkdir(n), makedirs(n), remove(n), rename(n, \"c\"), rename(\"c\", n), list_dir(n), list_dir(\".\"))\nprint(file_size(n), mtime(n), stat(n))";
    let src = main_of("from std.fs import file_size, is_dir, is_file, list_dir, makedirs, mkdir, mtime, read_bytes, read_head, remove, rename, stat, write_bytes", body);
    let bin = for_the_host(&dir.0, &src);
    let here = dir.0.join("here");
    let got = in_a_new_directory(&bin, &here, &[("TRACE", "1")], "");
    assert!(!got.1.lines().any(|l| !l.starts_with("args") && !["open 0", "read 0", "close 0"].contains(&l) && !l.starts_with("read ")), "{}", got.1);
    let o = Command::new(env!("CARGO_BIN_EXE_pat")).args(["run", "--interp"]).arg(dir.0.join("p.pat")).current_dir(&here).output().unwrap();
    assert_eq!(got.0, String::from_utf8_lossy(&o.stdout), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(got.0.contains("file name contained an unexpected NUL byte"));
}

/// std.gzip gives what it gives on the host, in the interpreter and compiled
/// (tests/data/freestanding_gzip.pat): in memory, files of every mode, plain
/// ones, damaged ones, what does not open, `/dev/stdin`; and its files have
/// the same bytes, however few a call of the system moves. The address
/// sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_gzip_files_of_edios_are_the_hosts() {
    let (dir, checked) = (Dir::new("edios_gzip"), Dir::new("edios_gzip_checked"));
    let (file, input) = (root().join("tests/data/freestanding_gzip.pat"), dir.0.join("input"));
    let src = std::fs::read_to_string(&file).unwrap();
    // `one\ntwo\n`, zipped
    std::fs::write(&input, [31u8, 139, 8, 0, 0, 0, 0, 0, 0, 255, 203, 207, 75, 229, 42, 41, 207, 231, 2, 0, 230, 11, 186, 18, 8, 0, 0, 0]).unwrap();
    let zipped = std::fs::read(&input).unwrap();
    type Told = ((String, String, Option<i32>), std::collections::BTreeMap<String, Vec<u8>>);
    // the answer to an input that is a pipe, or a file, and the files left
    let run = |at: &str, bin: &Path, args: &[&str], settings: &[(&str, &str)], piped: bool| -> Told {
        let here = dir.0.join(at);
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", if piped { "exec \"$0\" \"$@\"" } else { "exec \"$0\" \"$@\" < ../input" }]).arg(bin).args(args).current_dir(&here);
        let said = answer(c.env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied()), if piped { &zipped } else { b"" });
        let left = std::fs::read_dir(&here).unwrap().map(|e| e.unwrap()).filter(|e| e.path().is_file());
        (said, left.map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap())).collect())
    };
    let same = |got: &Told, want: &Told, what: &str| {
        assert_eq!(got.0, want.0, "{}", what);
        assert!(got.1.keys().eq(want.1.keys()), "{}: {:?}", what, got.1.keys());
        for (name, bytes) in &got.1 {
            assert!(*bytes == want.1[name], "{}: other bytes in {}", what, name);
        }
    };
    let (edios, host, interpreted, sanitized) = std::thread::scope(|s| {
        let sanitized = s.spawn(|| sanitized(&checked.0).map(|flags| built_for_the_host(&checked.0, &src, &[], flags)));
        let host = s.spawn(|| on_the_host(&dir.0, &file));
        let interpreted = s.spawn(|| run("interp", Path::new(env!("CARGO_BIN_EXE_pat")), &["run", "--interp", file.to_str().unwrap()], &[], true));
        (for_the_host(&dir.0, &src), host.join().unwrap(), interpreted.join().unwrap(), sanitized.join().unwrap())
    });
    let want = run("here", &host, &[], &[], true);
    assert_eq!((want.0 .1.as_str(), want.0 .2), ("", Some(0)), "{}", want.0 .0);
    for part in ["300 6 259 true\n", "lines.bgzf true 13679 characters", "\n  truncated compressed data\n", "\n  corrupt compressed data\n", "r cannot open no/x\n", "Is a directory (os error 21)", "true one\ntwo\n"] {
        assert!(want.0 .0.contains(part), "{}: {}", part, want.0 .0);
    }
    assert!(want.1.len() > 40 && want.1["one.bgzf"].len() > want.1["one.w"].len());
    same(&interpreted, &want, "the interpreter");
    for (reads, writes) in [("1000000", "1000000"), ("7", "4095"), ("4095", "7")] {
        same(&run("here", &edios, &[], &[("READ_MOST", reads), ("WRITE_MOST", writes)], true), &want, &format!("{} a read, {} a write", reads, writes));
    }
    // (a file as its input: whether a second open of it starts again is the system's)
    same(&run("here", &edios, &[], &[], false), &run("here", &host, &[], &[], false), "a file as its input");
    if let Some(edios) = sanitized {
        same(&run("here", &edios, &[], &[("READ_MOST", "4095")], true), &want, "with the sanitizer");
    }
}

/// What a gzip file of edios fails with: a file that takes nothing or a full
/// disk, for each writer (tests/data/io/writes.pat), a read that fails,
/// whichever it is, no memory for zlib; each is the host's IoError, or the end
/// of the program where it is one there. A task that reads or writes one
/// leaves the others run, and a long file is read and written in the memory
/// of a short one. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn what_a_gzip_file_of_edios_fails_with() {
    let dirs = ["edios_gzip_writes", "edios_gzip_fails"].map(Dir::new);
    let flags = sanitized(&dirs[0].0).unwrap_or_default();
    let files = ["io/writes.pat", "freestanding_gzip_fails.pat"].map(|f| root().join("tests/data").join(f));
    let (host, bins) = std::thread::scope(|s| {
        let host = s.spawn(|| on_the_host(&dirs[0].0, &files[0]));
        let made = [0, 1].map(|at| {
            let (dir, src) = (&dirs[at].0, std::fs::read_to_string(&files[at]).unwrap());
            s.spawn(move || built_for_the_host(dir, &src, &[], flags))
        });
        (host.join().unwrap(), made.map(|m| m.join().unwrap()))
    });
    let run = |at: usize, args: &[&str], limit: &str, settings: &[(&str, &str)]| {
        let here = dirs[at].0.join("here");
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", &format!("trap '' XFSZ; ulimit -f {}; exec \"$0\" \"$@\"", limit)]).arg(&bins[at]).args(args).current_dir(&here);
        answer(c.env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied()), b"")
    };

    let o = Command::new("sh").args(["-c", "trap '' XFSZ; ulimit -f 0; exec \"$0\" out"]).arg(&host).current_dir(&dirs[0].0).output().unwrap();
    let want = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(want.contains("\nw IoError(\"write: File too large (os error 27)\")\ntrue false Ok(none)\nbgzf IoError"), "{}", want);
    assert_eq!(run(0, &["out"], "0", &[]), (want.clone(), String::new(), Some(0)));
    assert_eq!(run(0, &["out"], "unlimited", &[("DISK", "0")]), (want.replace("File too large (os error 27)", "No space left on device (os error 28)"), String::new(), Some(0)));

    let (out, trace, code) = run(1, &["reads"], "unlimited", &[("TRACE", "1")]);
    assert_eq!((out.lines().count(), code), (3, Some(0)), "{}{}", out, trace);
    let all = calls_of(&trace, "read").len();
    assert!((15..60).contains(&all), "{} reads", all);
    for at in 1..=all {
        let (failed, err, code) = run(1, &["reads"], "unlimited", &[("READ_FAILS_AT", &at.to_string())]);
        assert_eq!((err.as_str(), code), ("", Some(0)), "the read {}", at);
        let other: Vec<(&str, &str)> = failed.lines().zip(out.lines()).filter(|(a, b)| a != b).collect();
        assert!(matches!(other[..], [(a, _)] if a.contains(" Err(IoError(\"Input/output error (os error 5)\")) ")), "the read {}: {:?}", at, other);
    }

    // with less and less memory: an error of the file, or the end
    let with = |memory: usize| run(1, &["reads"], "unlimited", &[("MEMORY", &memory.to_string())]);
    let (mut few, mut enough) = (0, 1 << 28);
    while enough - few > 1000 {
        let half = (few + enough) / 2;
        if with(half).0 == out { enough = half } else { few = half }
    }
    let mut told = BTreeSet::new();
    for part in 1..30 {
        let (said, err, code) = with(enough * part / 30);
        assert!(matches!(code, Some(0) | Some(1)) && !err.contains("ERROR"), "{} of 30: {:?} {} {}", part, code, said, err);
        told.insert(if code == Some(0) { said } else { err });
    }
    for part in ["IoError: write: Cannot allocate memory (os error 12)\n", "panic: out of memory\n"] {
        assert!(told.iter().any(|t| t.contains(part)), "{}: {:?}", part, told);
    }

    let sum: i64 = (0..9000i64).map(|i| i * i % 7919).sum();
    assert_eq!(run(1, &["tasks"], "unlimited", &[]), (format!("Ok(none) {sum} {sum}\n").repeat(2), String::new(), Some(0)));

    // (MEMORY counts what is freed too; 22 MB of text)
    for times in ["1", "1000"] {
        let (out, err, code) = run(1, &["long", times], "unlimited", &[("MEMORY", "2000000")]);
        assert_eq!((out, err.as_str(), code), (["z", "t"].map(|n| format!("{} {}000\n", n, times)).concat(), "", Some(0)), "{} times", times);
    }
}

/// A figure's files (tests/data/freestanding_figure.pat) have the bytes that
/// the host's have, svg, png and pdf, whatever a write moves; one that cannot
/// be made or written whole is the same error as there (no such directory, a
/// directory of that name, a file that grows past a limit), and so is a full
/// disk; no memory for zlib is the end of the program. The library holds
/// zlib, whose names a linker finds in it, and asks for no function besides
/// those of files and tasks. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_figure_of_edios_has_the_files_of_the_hosts() {
    let dir = Dir::new("edios_figure");
    let here = dir.0.join("here");
    let file = root().join("tests/data/freestanding_figure.pat");
    let (edios, host) = std::thread::scope(|s| {
        let host = s.spawn(|| on_the_host(&dir.0, &file));
        let flags = sanitized(&dir.0).unwrap_or_default();
        (built_for_the_host(&dir.0, &std::fs::read_to_string(&file).unwrap(), &[], flags), host.join().unwrap())
    });

    let bytes = std::fs::read(dir.0.join("p.a")).unwrap();
    let (members, _) = read_archive(&bytes);
    let (mut defined, mut undefined) = (BTreeSet::new(), BTreeSet::new());
    for (name, o) in &members {
        let (d, u) = read_object(name, o, object::Architecture::Aarch64);
        defined.extend(d);
        undefined.extend(u);
    }
    for s in ZLIB {
        assert!(members.iter().any(|(m, _)| *m == format!("{}.o", s)), "no {}", s);
    }
    let given = sections();
    let mut want = listed("program.txt");
    want.extend(["args", "files", "tasks"].iter().flat_map(|s| given[*s].clone()));
    assert_eq!(undefined.difference(&defined).cloned().collect::<BTreeSet<_>>(), want);

    // the answer, and each file that is there after it
    let names = ["a.svg", "a.png", "a.pdf", "no/a.svg", "no/a.png", "no/a.pdf", "d.svg", "d.png", "d.pdf"];
    let draw = |bin: &Path, names: &[&str], limit: &str, settings: &[(&str, &str)]| {
        let _ = std::fs::remove_dir_all(&here);
        for d in ["d.svg", "d.png", "d.pdf"] {
            std::fs::create_dir_all(here.join(d)).unwrap();
        }
        let mut c = Command::new("sh");
        c.args(["-c", &format!("trap '' XFSZ; ulimit -f {}; exec \"$0\" \"$@\"", limit)]).arg(bin).args(names).current_dir(&here);
        let said = answer(c.env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied()), b"");
        (said, ["a.svg", "a.png", "a.pdf"].map(|f| std::fs::read(here.join(f)).unwrap_or_default()))
    };
    let same = |got: &((String, String, Option<i32>), [Vec<u8>; 3]), want: &((String, String, Option<i32>), [Vec<u8>; 3]), what: &str| {
        assert_eq!(got.0, want.0, "{}", what);
        for (i, f) in ["svg", "png", "pdf"].iter().enumerate() {
            assert!(got.1[i] == want.1[i], "{}: the {} has other bytes, {} and {}", what, f, got.1[i].len(), want.1[i].len());
        }
    };
    let whole = draw(&host, &names, "unlimited", &[]);
    let no = "No such file or directory (os error 2)";
    let is = "Is a directory (os error 21)";
    let said = format!("written\nwritten\nwritten\nopen no/a.svg: {no}\nstd.plot: cannot open no/a.png for writing\nstd.plot: cannot open no/a.pdf for writing\nopen d.svg: {is}\nstd.plot: cannot open d.png for writing\nstd.plot: cannot open d.pdf for writing\n");
    assert_eq!(whole.0, (said, String::new(), Some(0)));
    assert!(whole.1[0].starts_with(b"<svg") && whole.1[1].starts_with(b"\x89PNG") && whole.1[2].starts_with(b"%PDF") && whole.1.iter().all(|f| f.len() > 4096));
    for most in ["1000000", "77"] {
        same(&draw(&edios, &names, "unlimited", &[("WRITE_MOST", most)]), &whole, &format!("{} a write", most));
    }

    // (blocks of 512 bytes: each file is longer)
    let cut = "File too large (os error 27)";
    let said = format!("write: {cut}\nstd.plot: cannot write a.png\nstd.plot: cannot write a.pdf\n");
    for (bin, what) in [(&host, "the host"), (&edios, "edios")] {
        assert_eq!(draw(bin, &names[..3], "4", &[]).0, (said.clone(), String::new(), Some(0)), "{} past the limit", what);
    }
    for (at, (name, says)) in names.iter().zip(["write: No space left on device (os error 28)", "std.plot: cannot write a.png", "std.plot: cannot write a.pdf"]).enumerate() {
        let got = draw(&edios, &[name], "unlimited", &[("DISK", "4500")]);
        assert_eq!((got.0, got.1[at].len()), ((format!("{}\n", says), String::new(), Some(0)), 4500), "{} on a full disk", name);
    }

    // the least memory a picture is drawn with; with less, down to where
    // zlib's own is refused, the program ends, or the file has no page
    let with = |memory: usize| draw(&edios, &["a.png"], "unlimited", &[("MEMORY", &memory.to_string())]);
    let (mut few, mut enough) = (0, 1 << 26);
    while enough - few > 1000 {
        let half = (few + enough) / 2;
        if with(half).0 .0 == "written\n" { enough = half } else { few = half }
    }
    assert!(with(enough).1[1] == whole.1[1]);
    for less in [1000, 20_000, 60_000, 120_000, 180_000, 240_000, 300_000, 360_000] {
        let (out, err, code) = with(enough - less).0;
        let ends = code == Some(1) && out.is_empty() && err.contains("out of memory");
        assert!(ends || (code == Some(0) && less < 5000 && out == "std.plot: cannot open a.png for writing\n"), "{} less: {:?} {} {}", less, code, out, err);
    }
}

/// zlib's names, and those of the C library under gz_open, are a program's
/// own, one it exports and one of the C it is linked with, whether it has
/// zlib from std.gzip, from a figure or not at all.
#[test]
fn zlibs_names_are_a_programs_own() {
    let dir = Dir::new("zlib_names");
    let (file, lib) = (dir.0.join("z.pat"), dir.0.join("z.a"));
    let exported = ["crc32", "deflate", "inflate", "gzread", "gzopen", "gzclose", "adler32", "dup", "lseek"];
    let mine: String = exported.iter().map(|name| format!("\nexport def {}(n: int) -> int:\n    \"\"\"Mine.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n + 1\n", name)).collect();
    let gzips = "print(gunzip(gzip([uint8(1)])), gz_open(\"a\", \"w\").is_ok())\n";
    let figure = "try:\n    var fig = Figure(200, 150)\n    fig.savefig(\"a.png\")\nexcept ValueError as e:\n    print(e.message())\n";
    // (an extern of a function that the library declares too has its type)
    for (imports, more, zlib, linked) in [("", "", false, "compress2"), ("from std.gzip import gunzip, gz_open, gzip\n\n", gzips, true, "uncompress"), ("from std.plot import Figure\n\n", figure, true, "uncompress")] {
        let own = format!("extern \"C\":\n    fn {}(n: int) -> int\n{}", linked, mine);
        let calls = format!("unsafe:\n    print({}(crc32(1)), gzread(1))\nprint(write_file(\"f\", \"x\"))\n", linked);
        std::fs::write(&file, main_that_throws(&format!("{}{}", imports, own), &format!("{}{}", calls, more))).unwrap();
        patc("aarch64-edios", &file, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (members, index) = read_archive(&bytes);
        assert_eq!(members.iter().any(|(m, _)| ZLIB.iter().any(|z| *m == format!("{}.o", z))), zlib);
        for name in exported {
            let places: Vec<&str> = index.iter().filter(|(n, _)| n == name).map(|(_, m)| m.as_str()).collect();
            assert_eq!(places, ["prog.o"], "{}", name);
        }
        let (_, undefined) = read_object("prog.o", members.iter().find(|(m, _)| m == "prog.o").unwrap().1, object::Architecture::Aarch64);
        assert!(undefined.contains(linked));
    }
}

/// The date, UTC everywhere, and random bytes: std.datetime's and
/// std.crypto's examples print what Python computes; the system is asked for 1
/// to 256 bytes a call (it ends the program else), which are all there in
/// their order; an error of its is a panic.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_date_and_the_random_bytes_of_edios_are_its_systems() {
    let dir = Dir::new("edios_date");
    for name in ["datetime", "crypto"] {
        let text = |file: String| std::fs::read_to_string(root().join(file)).unwrap();
        let bin = for_the_host(&dir.0, &text(format!("examples/{}.pat", name)));
        let want = text(format!("tests/{}_expected.txt", name));
        assert_eq!(answer(&mut Command::new(&bin), b""), (want, String::new(), Some(0)), "{}", name);
    }

    let bin = for_the_host(&dir.0, &main_of("from std.time import time_ns, local_utc_offset\nfrom std.datetime import datetime_now, date_today", "print(time_ns(), local_utc_offset(1700000000))\nprint(datetime_now(), datetime_now(Some(3600)), date_today())"));
    for (date, want) in [
        ("0", "0 0\n1970-01-01 00:00:00 1970-01-01 01:00:00+01:00 1970-01-01\n"),
        ("1709247599123456789", "1709247599123456789 0\n2024-02-29 22:59:59.123456 2024-02-29 23:59:59.123456+01:00 2024-02-29\n"),
    ] {
        assert_eq!(answer(Command::new(&bin).env("DATE", date).env("TZ", "Asia/Tokyo"), b""), (want.to_string(), String::new(), Some(0)));
    }
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let before = now();
    let (out, _, _) = answer(&mut Command::new(&bin), b"");
    let told: u128 = out.split(' ').next().unwrap().parse().unwrap();
    assert!(before <= told && told <= now(), "{}", out);

    // (the bytes of freestanding_sections.c are 0, 1, 2...)
    let body = "var at = 0\nfor n in [0, 1, 256, 257, 1000]:\n    var bytes = random_bytes(n)\n    var right = len(bytes) == n\n    for i in range(len(bytes)):\n        right = right and int(bytes[i]) == (at + i) % 256\n    at += n\n    print(n, right)\nprint(os_seed() == 0xf1f0efeeedecebea)";
    let bin = for_the_host(&dir.0, &main_of("from std.crypto import random_bytes\nfrom std.random import os_seed", body));
    let lines = ["0 true\n", "1 true\n", "256 true\n", "257 true\n", "1000 true\n", "true\n"];
    let (out, trace, code) = answer(Command::new(&bin).env("TRACE", "1"), b"");
    assert_eq!((out, code), (lines.concat(), Some(0)), "{}", trace);
    // none, 1, 1, 2, 4, then the seed's
    assert_eq!(calls_of(&trace, "random"), [0; 9]);
    for (at, errno, printed) in [("1", "5", 1), ("4", "11", 3), ("9", "777", 5)] {
        let got = answer(Command::new(&bin).env("RANDOM_FAILS_AT", at).env("RANDOM_FAILS", errno), b"");
        assert_eq!(got, (lines[..printed].concat(), "panic: RuntimeError: getentropy failed\n".to_string(), Some(1)), "the call {}", at);
    }
}

/// `getentropy` is a program's own name, beside random_bytes too.
#[test]
fn the_name_getentropy_is_a_programs_own() {
    let dir = Dir::new("random_names");
    let (file, lib) = (dir.0.join("r.pat"), dir.0.join("r.a"));
    std::fs::write(&file, main_of("from std.crypto import random_bytes\n\nexport def getentropy(n: int) -> int:\n    \"\"\"Mine.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n + 1", "print(random_bytes(getentropy(1)))")).unwrap();
    patc("aarch64-edios", &file, &lib, &[]).unwrap();
    let bytes = std::fs::read(&lib).unwrap();
    let (_, index) = read_archive(&bytes);
    let places: Vec<&str> = index.iter().filter(|(n, _)| n == "getentropy").map(|(_, m)| m.as_str()).collect();
    assert_eq!(places, ["prog.o"]);
}

/// The platform module: each function has its signature, all are there,
/// nothing at the top level runs, and its object defines their linker
/// names alone.
#[test]
fn a_platform_module_gives_the_functions_of_its_system() {
    let dir = Dir::new("platform");
    let good = std::fs::read_to_string(root().join("tests/data/freestanding_platform.pat")).unwrap();
    let (file, obj) = (dir.0.join("m.pat"), dir.0.join("m.o"));
    let compile = |src: &str, target: &str, more: &[&str]| {
        std::fs::write(&file, src).unwrap();
        patc(target, &file, &obj, more).map_err(|e| e.replace(&format!("{}/", dir.0.display().to_string().replace('\\', "/")), ""))
    };
    let refused = |src: &str| compile(src, "aarch64-edios", &[PLATFORM_FLAG]).unwrap_err();
    compile(&good, "aarch64-edios", &[PLATFORM_FLAG]).unwrap();
    let (defined, undefined) = read_object("m.o", &std::fs::read(&obj).unwrap(), object::Architecture::Aarch64);
    let mut names: BTreeSet<String> = sections().into_values().flatten().collect();
    names.insert("pat_sys_back".into());
    assert_eq!(defined, names);
    assert!(undefined.contains("system_call"));
    std::fs::remove_file(&obj).unwrap();

    let line = |text: &str| good.lines().position(|l| l.starts_with(text)).unwrap() + 1;
    let without = good.replace("def clock(", "def clocks(").replace("def poll(", "def polls(").replace("def back(", "def backs(").replace("def date(", "def dates(").replace("def random(", "def randoms(");
    let e = refused(&without);
    assert!(e.contains("m.pat: error: the platform module lacks:"), "{}", e);
    std::fs::write(&file, &without).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).args(["--target", "aarch64-edios", PLATFORM_FLAG]).arg(&file).arg("-o").arg(&obj).output().unwrap();
    let all = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(all.contains("\n    def clock() -> int\n    def date() -> int\n    def random(to: ptr[uint8], n: int) -> int\n    def poll(child: int) -> int\n    def back(file: int, n: int) -> int"), "{}", all);
    for (from, to, says) in [
        ("def mkdir(name: ptr[uint8], n: int)", "def mkdir(name: ptr[uint8], n: int32)", "the platform module's `mkdir` is `def mkdir(name: ptr[uint8], n: int) -> int`"),
        ("def mkdir(name: ptr[uint8], n: int)", "def mkdir(name: str, n: int)", "the platform module's `mkdir` is `def mkdir(name: ptr[uint8], n: int) -> int`"),
        ("def wait(child: int) -> int", "def wait(child: int, more: int = 0) -> int", "the platform module's `wait` is `def wait(child: int) -> int`"),
        ("def date() -> int", "def date(zone: int) -> int", "the platform module's `date` is `def date() -> int`"),
        ("def random(to: ptr[uint8], n: int)", "def random(to: ptr[int], n: int)", "the platform module's `random` is `def random(to: ptr[uint8], n: int) -> int`"),
        ("def close(file: int)", "export def close(file: int)", "`close` is a function of the platform module: write `def`, patc gives it its linker name"),
    ] {
        let e = refused(&good.replace(from, to));
        assert!(e.contains(&format!("m.pat:{}:", line(from))) && e.contains(says), "{}", e);
    }

    let end = good.lines().count() + 1;
    let runs = "a platform module's top level holds definitions and constant values alone";
    for statement in ["print(\"hello\")", "STARTED = clock()", "if OWN < 0:\n    pass", "for i in range(3):\n    pass"] {
        let e = refused(&format!("{}{}\n", good, statement));
        assert!(e.starts_with(&format!("m.pat:{}:", end)) && e.contains(runs) && e.lines().count() == 1, "{}: {}", statement, e);
    }
    std::fs::write(dir.0.join("other.pat"), "\"\"\"Imported.\"\"\"\n\nSIZE = 4\nprint(SIZE)\n").unwrap();
    let e = refused(&good.replace("extern \"C\":", "from other import SIZE\n\nextern \"C\":"));
    assert!(e.contains("other.pat:4:") && e.contains(runs), "{}", e);
    let held = "from std.ptr import static_alloc\nfrom std.crypto import encode_utf8\n\nROOM: ptr[uint8] = static_alloc(16)\nTEXT = encode_utf8(\"text\")\nSIZES = [1, 2, OWN]\nBOTH = OWN * 2 + 1\nvar last: ptr[uint8] = null()\nvar count = 0\n";
    compile(&format!("{}{}", good, held), "aarch64-edios", &[PLATFORM_FLAG]).unwrap();
    std::fs::remove_file(&obj).unwrap();

    let e = refused(&format!("{}\nexport def more() -> int:\n    \"\"\"Look.\n\n    returns: 1.\n    \"\"\"\n    return 1 if exists(\"x\") else 0\n", good));
    assert!(e.contains("a platform module of aarch64-edios does not have std.fs (`exists`)"), "{}", e);
    for (body, what) in [("len(\"text\")", "the values the runtime makes"), ("sum([OWN, 2])", "`sum`"), ("int(str(OWN))", "`int`")] {
        let e = refused(&good.replace("return ask(CLOCK)", &format!("return {}", body)));
        assert!(e.starts_with("m.pat:") && e.contains("a platform module of aarch64-edios does not have ") && e.contains(what), "{}: {}", body, e);
    }
    compile(&good.replace("return ask(CLOCK)", "panic(\"no clock\")"), "aarch64-edios", &[PLATFORM_FLAG]).unwrap();
    std::fs::remove_file(&obj).unwrap();
    let e = compile(&good, "aarch64-none", &[PLATFORM_FLAG]).unwrap_err();
    assert!(e.contains("is for a target whose system has a platform module: --target aarch64-edios"), "{}", e);
    std::fs::write(&file, &good).unwrap();
    let e = patc("aarch64-edios", &file, &dir.0.join("m.a"), &[PLATFORM_FLAG]).unwrap_err();
    assert!(e.contains("a platform module is an object the system's programs are linked with"), "{}", e);
    let e = compile("\"\"\"A program.\"\"\"\n\nexport def pat_sys_clock() -> int:\n    \"\"\"Mine.\n\n    returns: 0.\n    \"\"\"\n    return 0\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", "aarch64-edios", &[]).unwrap_err();
    assert!(e.contains("pat_sys_clock"), "{}", e);
}

/// The text of a program of tests/data/freestanding_tasks.
fn task_program(name: &str) -> String {
    std::fs::read_to_string(root().join("tests/data/freestanding_tasks").join(name)).unwrap()
}

/// A program on the system of freestanding_sections.c, whose clock moves when
/// the program waits alone; it ends within a minute.
fn with_tasks(bin: &Path, settings: &[(&str, &str)], input: &str) -> (String, String, Option<i32>) {
    let mut c = Command::new("perl");
    c.args(["-e", "alarm 60; exec @ARGV"]).arg(bin).env("CLOCK", "still").envs(settings.iter().copied());
    answer(&mut c, input.as_bytes())
}

/// Tasks, channels, locks, events, the errors and the panics of tasks give
/// what they give on the host.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_tasks_of_edios_answer_as_the_hosts() {
    let dir = Dir::new("edios_tasks");
    let mut programs: Vec<(String, String)> = ["channels", "concurrency", "copy_classes", "events", "sync", "unwrap_panics", "kitchen_sink"]
        .iter()
        .map(|n| (n.to_string(), std::fs::read_to_string(root().join("examples").join(format!("{}.pat", n))).unwrap()))
        .collect();
    programs.extend(["sleeps.pat", "panics.pat"].map(|n| (n.to_string(), task_program(n))));
    for (name, src) in programs {
        let edios = for_the_host(&dir.0, &src);
        // (a place in the pool for every task, as there, on any machine)
        let mut want = answer(Command::new(on_the_host(&dir.0, &dir.0.join("p.pat"))).env("PAT_THREADS", "16"), b"");
        if name == "panics.pat" {
            // a panic's text is cut to its room there
            let cut = format!("panic: task 6 {}", "x".repeat(3000));
            assert!(want.1.contains(&cut), "{}", want.1);
            want.1 = want.1.replace(&cut, &cut[..7 + 1023]);
        }
        assert_eq!(want.2, Some(0), "{}: {:?}", name, want);
        assert_eq!(with_tasks(&edios, &[], ""), want, "{}", name);
    }
    // a handle let go unended, of a task and of a future, is named by its place
    let handles = std::fs::read_to_string(root().join("tests/data/pool/handles.pat")).unwrap();
    let edios = for_the_host(&dir.0, &handles);
    let host = on_the_host(&dir.0, &dir.0.join("p.pat"));
    for case in ["list", "raised", "local"] {
        let want = answer(Command::new(&host).arg(case).env("PAT_THREADS", "16"), b"");
        let mut c = Command::new("perl");
        let got = answer(c.args(["-e", "alarm 60; exec @ARGV"]).arg(&edios).arg(case).env("CLOCK", "still"), b"");
        assert!(want.2 == Some(0) || want.1.contains("p.pat:") && want.1.contains(" was dropped without "), "{}: {:?}", case, want);
        assert_eq!(got, want, "{}", case);
    }
}

/// Tasks at the two ends of a pipe that holds less than they carry (the
/// system stops a program that reads an empty one or writes a full one), and
/// of a pipe of the program's own: it prints more than its reader takes
/// before the input's end.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_tasks_of_edios_wait_for_one_another_in_the_system() {
    use std::io::{BufRead, Read, Write};
    let dir = Dir::new("edios_pipes");
    let bin = for_the_host(&dir.0, &task_program("pipes.pat"));
    for room in ["1", "7", "100", "5000"] {
        let got = with_tasks(&bin, &[("PIPE", room)], "");
        assert_eq!(got, ("93890 5000\n100000\n".into(), String::new(), Some(0)), "a pipe of {} bytes", room);
    }
    // an interrupted wait goes on; an error of the wait is the program's end,
    // what the files hold sent through the program's own pipes first
    let (out, err, code) = with_tasks(&bin, &[("READY_FAILS_AT", "9"), ("READY_FAILS", "4")], "");
    assert_eq!((out.as_str(), code), ("93890 5000\n100000\n", Some(0)), "{}", err);
    let (_, err, code) = with_tasks(&bin, &[("READY_FAILS_AT", "9"), ("READY_FAILS", "22")], "");
    assert!(code == Some(1) && err.contains("RuntimeError: waiting failed: Invalid argument (os error 22)"), "{}", err);

    let bin = for_the_host(&dir.0, &task_program("full.pat"));
    let whole = |out: &str| out.lines().count() == 6000 && out.lines().all(|l| l.split_once(' ').is_some_and(|(_, xs)| xs == "x".repeat(200)));
    for settings in [&[][..], &[("OWN_FAILS", "1")][..]] {
        let (out, err, code) = with_tasks(&bin, settings, "a\nb\nc\n");
        assert!(code == Some(0) && err == "three\n3\n" && whole(&out), "{:?}: {}", settings, err);
    }
    let mut p = Command::new("perl");
    p.args(["-e", "alarm 60; exec @ARGV"]).arg(&bin).env("CLOCK", "real");
    p.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut p = p.spawn().unwrap();
    let (mut to, mut says) = (p.stdin.take().unwrap(), std::io::BufReader::new(p.stderr.take().unwrap()));
    let lines = "a line of an input longer than the pipe that carries it\n".repeat(4000);
    let (mut first, mut rest, mut out) = (String::new(), String::new(), String::new());
    // (a program that waits for its reader here takes no more of its input)
    to.write_all(lines.as_bytes()).unwrap();
    says.read_line(&mut first).unwrap();
    to.write_all(lines.as_bytes()).unwrap();
    drop(to);
    p.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    says.read_to_string(&mut rest).unwrap();
    assert_eq!((first.as_str(), rest.as_str(), p.wait().unwrap().code()), ("three\n", "8000\n", Some(0)));
    assert!(whole(&out));
}

/// A task waits for a child, for the input, for a lock that is held over a
/// sleep, while another one goes on.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_task_of_edios_waits_while_another_works() {
    let dir = Dir::new("edios_waits");
    let bin = for_the_host(&dir.0, &task_program("waits.pat"));
    let (out, err, code) = with_tasks(&bin, &[], "a\nb\nc");
    let at = |l: &str| out.lines().position(|x| x == l).unwrap_or_else(|| panic!("no `{}`: {}{}", l, out, err));
    assert_eq!((err.as_str(), code), ("", Some(0)), "{}", out);
    assert!(at("waiting for slow") < at("tick 0") && at("tick 0") < at("7") && at("7") < at("tick 3"), "{}", out);
    assert_eq!(out.lines().filter(|l| l.starts_with("input ")).collect::<Vec<_>>(), ["input a", "input b", "input c"]);
    assert_eq!(out.lines().filter(|l| l.starts_with("writer ")).collect::<Vec<_>>(), ["writer 1", "writer 4", "writer 7"]);
    assert!(out.lines().filter(|l| l.starts_with("reader ")).count() == 6 && out.ends_with("\n3\n"), "{}", out);
}

/// Tasks that read standard input together have each line once, however few
/// bytes a read gives: a task that waits for the rest of a line has the reader
/// alone until the line is whole. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn tasks_of_edios_read_stdin_together() {
    let (dir, checked) = (Dir::new("edios_shared_stdin"), Dir::new("edios_shared_stdin_checked"));
    let src = task_program("shared_stdin.pat");
    let input: String = (1..=5000).map(|i| format!("{}\n", i)).collect();
    let mut bins = vec![for_the_host(&dir.0, &src)];
    bins.extend(sanitized(&checked.0).map(|flags| built_for_the_host(&checked.0, &src, &[], flags)));
    for bin in &bins {
        for most in ["3", "1000", "100000"] {
            // (the sanitizer may say first that it does not know a task's stack)
            let (out, err, code) = with_tasks(bin, &[("READ_MOST", most), ("ASAN_OPTIONS", "detect_leaks=0")], &input);
            assert_eq!((out.as_str(), code), ("6\n4\n4996 12502490\n[] true\n", Some(0)), "{}, {} bytes a read: {}", bin.display(), most, err);
            assert!(err.ends_with("detached task failed: panic: one line is enough\n") && !err.contains("ERROR"), "{}", err);
        }
    }
}

/// Three hundred tasks that wait at once for as many files (`ready` is asked
/// for 128 at most), twenty thousand one after another on the same stack,
/// three hundred that sleep; their stacks are given back.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn many_tasks_of_edios_run_at_once_and_in_turn() {
    let dir = Dir::new("edios_many");
    let bin = for_the_host(&dir.0, &task_program("many.pat"));
    let (out, trace, code) = with_tasks(&bin, &[("TRACE", "1")], "");
    assert_eq!((out.as_str(), code), ("44850\n199990000\n44850\n", Some(0)), "{}", &trace[trace.len().saturating_sub(500)..]);
    let (taken, given) = (calls_of(&trace, "stack"), calls_of(&trace, "unstack"));
    assert!(taken.len() < 1300 && taken.iter().max() > Some(&300) && given.last() < Some(&60), "{} taken, {:?} left", taken.len(), given.last());
    // with room for twenty stacks the tasks take turns
    let few = main_of(
        "from std.sync import Channel\n\ndef takes(c: Channel[int]) -> int:\n    \"\"\"Wait.\n\n    c: for this.\n    returns: an item.\n    \"\"\"\n    return c.recv().unwrap()\n",
        "var c: Channel[int] = Channel(1)\nvar ts = [spawn takes(c.clone()) for i in range(300)]\nfor i in range(300):\n    c.send(i)\nprint(sum([t.join() for t in ts]))",
    );
    let bin = for_the_host(&dir.0, &few);
    assert_eq!(with_tasks(&bin, &[("STACKS", "20")], ""), ("44850\n".into(), String::new(), Some(0)));
    let (_, err, code) = with_tasks(&bin, &[("STACKS", "0")], "");
    assert_eq!((err.as_str(), code), ("panic: RuntimeError: cannot start the thread pool (no thread could be created)\n", Some(1)));
}

/// The end of a program with tasks: nothing left to wait for is a deadlock,
/// `exit()` in a task or beside one ends them all, a panic of `main` too; the
/// open files' pages are sent first.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_program_of_edios_ends_with_its_tasks() {
    let dir = Dir::new("edios_ends");
    let here = dir.0.join("here");
    let parts = "from std.future import sleep\nfrom std.sync import Channel, Arc, Mutex\n\n\
        def waits(c: Channel[int]) -> int:\n    \"\"\"Wait.\n\n    c: for this.\n    returns: an item.\n    \"\"\"\n    return c.recv().unwrap()\n\n\
        def leaves():\n    \"\"\"End the program.\"\"\"\n    var f = open(\"g\", \"w\").unwrap()\n    f.write(\"too\").unwrap()\n    exit(9)\n";
    let open = "var f = open(\"f\", \"w\").unwrap()\nf.write(\"kept\").unwrap()\nvar c: Channel[int] = Channel(1)\n";
    let deadlock = "panic: deadlock: every task is waiting and nothing can wake one\n";
    for (body, out, err, status) in [
        ("var t = spawn waits(c.clone())\nprint(t.join())", "", deadlock, 1),
        ("var t = spawn waits(c.clone())\nblock_on(sleep(0.1))\nprint(\"slept\")\nprint(t.join())", "slept\n", deadlock, 1),
        ("var t = spawn waits(c.clone())\nblock_on(sleep(0.1))\nt.detach()\nprint(\"end\")", "end\n", deadlock, 1),
        ("var m = Arc(Mutex(1))\nvar g = m.lock()\nvar h = m.lock()\nprint(h.get(), g.get())", "", deadlock, 1),
        ("var t = spawn waits(c.clone())\nblock_on(sleep(0.1))\nexit(7)\nt.detach()", "", "", 7),
        ("var t = spawn leaves()\nprint(c.recv())\nt.detach()", "", "", 9),
        ("var t = spawn waits(c.clone())\nblock_on(sleep(0.1))\nt.detach()\npanic(\"enough\")", "", "panic: enough\n", 1),
    ] {
        let bin = for_the_host(&dir.0, &main_of(parts, &format!("{}{}", open, body)));
        let got = in_a_new_directory(&bin, &here, &[("CLOCK", "still")], "");
        assert_eq!(got, (out.to_string(), err.to_string(), Some(status)), "{}", body);
        assert_eq!(std::fs::read_to_string(here.join("f")).unwrap(), "kept", "{}", body);
        assert_eq!(std::fs::read_to_string(here.join("g")).ok(), body.contains("leaves").then(|| "too".to_string()), "{}", body);
    }
}

/// The locks and the conditions of green threads as C uses them
/// (tests/data/freestanding_green.c): a wait with a time limit ends by the
/// limit or by a signal before it, with the lock; a lock goes to those that
/// wait in their order.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_condition_of_green_threads_has_a_time_limit() {
    let dir = Dir::new("edios_green");
    let src = "\"\"\"One.\"\"\"\n\nextern \"C\":\n    fn condition_with_a_limit() -> int\n    fn readers_and_writers() -> int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        print(condition_with_a_limit(), readers_and_writers())\n";
    let bin = with_c_for_the_host(&dir.0, src, &["freestanding_green.c"]);
    for clock in ["still", "real"] {
        assert_eq!(with_tasks(&bin, &[("CLOCK", clock)], ""), ("12345236 12453\n".into(), String::new(), Some(0)), "{}", clock);
    }
}

/// A program on the system of freestanding_sections.c, with its sockets on
/// the host's clock; it ends within a minute.
fn with_sockets(bin: &Path, settings: &[(&str, &str)]) -> (String, String, Option<i32>) {
    let mut c = Command::new("perl");
    c.args(["-e", "alarm 60; exec @ARGV"]).arg(bin).env("CLOCK", "real").env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied());
    answer(&mut c, b"")
}

/// Every number that the system gave for a socket was closed, and once (a
/// second close, or a number left open at the end of `main`, is the end of
/// the program: freestanding_sections.c).
fn numbers_are_closed(trace: &str) -> usize {
    let given: usize = ["connect", "listen", "accept"].iter().map(|c| calls_of(trace, c).iter().filter(|n| **n >= 0).count()).sum();
    assert_eq!(calls_of(trace, "close").iter().filter(|n| **n == 0).count(), given);
    given
}

/// Clients and servers give what they give on the host, in the interpreter
/// and compiled: many side by side, two futures and two tasks on one
/// listener, a megabyte each way, a slow reader, an end that leaves, limits of
/// time, what is refused, the addresses; however few bytes a call moves,
/// however long a connection takes, and when another program takes one first.
/// Each number is closed once. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_connections_of_edios_answer_as_the_hosts() {
    let dir = Dir::new("edios_net");
    let file = root().join("tests/data/freestanding_net.pat");
    let src = std::fs::read_to_string(&file).unwrap();
    let limited = |bin: &Path, args: &[&str]| answer(Command::new("perl").args(["-e", "alarm 400; exec @ARGV"]).arg(bin).args(args).arg(&file).env("PAT_THREADS", "8"), b"");
    let edios = for_the_host(&dir.0, &src);
    let want = limited(&on_the_host(&dir.0, &dir.0.join("p.pat")), &[]);
    assert_eq!((want.1.as_str(), want.2), ("", Some(0)), "{}", want.0);
    assert!(want.0.contains("many: [60, 60]\n") && want.0.contains("each way: [sent, received, sent, received]\n") && want.0.contains("tasks: [10, 10] [5, 5, 5, 5]\n"), "{}", want.0);
    for args in [&["run"][..], &["run", "--interp"]] {
        assert_eq!(limited(Path::new(env!("CARGO_BIN_EXE_pat")), args), want, "{:?}", args);
    }
    let every: &[&[(&str, &str)]] = &[
        &[],
        &[("READ_MOST", "100"), ("WRITE_MOST", "77")],
        &[("CONNECT_LOOKS", "20"), ("READ_MOST", "4095")],
        &[("ACCEPT_FAILS_AT", "3")],
        &[("READ_FAILS_AT", "9"), ("READ_FAILS", "11")],
        &[("READ_FAILS_AT", "9"), ("READ_FAILS", "4")],
        &[("READY_FAILS_AT", "9"), ("READY_FAILS", "4")],
    ];
    for settings in every {
        assert_eq!(with_sockets(&edios, settings), want, "{:?}", settings);
    }
    let (out, trace, code) = with_sockets(&edios, &[("TRACE", "1")]);
    assert_eq!((out, code), (want.0.clone(), Some(0)));
    // (two for each connection of the program with itself)
    let closed = numbers_are_closed(&trace);
    assert!(closed > 250, "{}", closed);
    let checked = Dir::new("edios_net_asan");
    let Some(flags) = sanitized(&checked.0) else { return };
    let edios = built_for_the_host(&checked.0, &src, &[], flags);
    for settings in [every[0], every[3]] {
        let (out, err, code) = with_sockets(&edios, settings);
        assert!((&out, code) == (&want.0, Some(0)) && !err.contains("ERROR"), "{:?}, with the sanitizer: {}{}", settings, out, err);
    }
}

/// A task whose bytes are always there, so that it never waits, leaves the
/// others their turns.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn a_connection_of_edios_stops_no_task() {
    let dir = Dir::new("edios_net_turns");
    let parts = "from std.future import sleep\nfrom std.net import connect, listen\nfrom std.sync import Atomic\n\n\
        def ticks(n: Atomic):\n    \"\"\"Count now and then.\n\n    n: the count.\n    \"\"\"\n    for _ in range(5):\n        block_on(sleep(0.001))\n        n.add(1)\n\n\
        async def busy(n: Atomic) -> bool throws IoError:\n    \"\"\"Read bytes that are there until the count is 5.\n\n    n: the count.\n    returns: whether it came to it.\n    throws IoError: a socket failed.\n    \"\"\"\n    \
        l = listen(\"127.0.0.1\", 0)?\n    a = await connect(\"127.0.0.1\", l.port())\n    b = await l.accept()\n    await a.write(\"x\" * 40_000)\n    await sleep(0.1)\n    \
        t = spawn ticks(n.clone())\n    var came = false\n    for _ in range(40_000):\n        await b.read(1)\n        came = came or n.load() == 5\n    t.join()\n    return came\n";
    let src = main_that_throws(parts, "print(block_on(busy(Atomic(0))))");
    let bin = for_the_host(&dir.0, &src);
    assert_eq!(with_sockets(&bin, &[]), ("true\n".into(), String::new(), Some(0)));
}

/// An error of the system is that of the call, with Linux's text and number;
/// a connection that is not made is closed, one that fails is its owner's.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn an_error_of_a_connection_of_edios_is_told() {
    let dir = Dir::new("edios_net_errors");
    let body = "l = listen(\"127.0.0.1\", 0)?\nprint(block_on(says(l)))\nprint(block_on(says(l)))\nmatch listen(\"no..name\", 1):\n    case Ok(_):\n        print(\"listens\")\n    case Err(e):\n        print(e.message())";
    let says = "from std.net import connect, listen\n\nasync def says(l: Listener) -> str:\n    \"\"\"Talk.\n\n    l: a listener.\n    returns: what is said.\n    \"\"\"\n    try:\n        a = await connect(\"127.0.0.1\", l.port())\n        b = await l.accept()\n        await a.write(\"x\")\n        return await b.read(1)\n    except IoError as e:\n        return e.message().replace(str(l.port()), \"PORT\")\n";
    let src = main_that_throws(says, body);
    let bin = for_the_host(&dir.0, &src);
    let none = "listen no..name:1: No such file or directory (os error 2)";
    let said = |first: &str, second: &str| (format!("{first}\n{second}\n{none}\n"), Some(0));
    for (call, errno, text) in [
        ("CONNECT", "24", "connect 127.0.0.1:PORT: Too many open files (os error 24)"),
        ("ACCEPT", "24", "accept: Too many open files (os error 24)"),
        ("ACCEPT", "99", "accept: Cannot assign requested address (os error 99)"),
        ("READ", "104", "read: Connection reset by peer (os error 104)"),
        ("READ", "110", "read: Connection timed out (os error 110)"),
        ("READ", "777", "read: Unknown error (os error 777)"),
        ("WRITE", "32", "write: Broken pipe (os error 32)"),
        ("WRITE", "113", "write: No route to host (os error 113)"),
    ] {
        // (those of `accept` are at each multiple of the place)
        let (at, want) = if call == "ACCEPT" { ("1", said(text, text)) } else { ("1", said(text, "x")) };
        // a connection that nobody took is the next one's to accept
        let (out, trace, code) = with_sockets(&bin, &[(&format!("{}_FAILS", call), errno), (&format!("{}_FAILS_AT", call), at), ("TRACE", "1")]);
        assert_eq!((out, code), want, "{} {}: {}", call, errno, trace);
        numbers_are_closed(&trace);
    }
    // what `addresses` says of a connection that was not made
    for (errno, text) in [("111", "Connection refused"), ("110", "Connection timed out"), ("113", "No route to host"), ("101", "Network is unreachable"), ("2", "No such file or directory")] {
        let (out, trace, code) = with_sockets(&bin, &[("MAKING_FAILS", errno), ("TRACE", "1")]);
        let text = format!("connect 127.0.0.1:PORT: {} (os error {})", text, errno);
        assert_eq!((out, code), said(&text, &text), "{}", trace);
        assert_eq!((numbers_are_closed(&trace), calls_of(&trace, "accept").len()), (3, 0), "{}", trace);
    }
}

/// The C library's names that std.net calls are a program's own, with TCP and
/// without: those it exports, and those of the C it is linked with.
#[test]
fn the_sockets_names_are_a_programs_own() {
    let dir = Dir::new("net_names");
    let (file, lib) = (dir.0.join("n.pat"), dir.0.join("n.a"));
    let own: String = ["accept", "send", "recv"].iter().map(|n| format!("export def {}(n: int) -> int:\n    \"\"\"Mine.\n\n    n: a.\n    returns: b.\n    \"\"\"\n    return n + 1\n\n", n)).collect();
    let own = format!("extern \"C\":\n    fn close(n: int32) -> int32\n\n{}", own);
    let get = format!("from std.http import http_get\n\n{}", own);
    for (imports, body, net) in [(own.clone(), "", false), (format!("{}\n{}", CONNECTS, own), "print(block_on(asks()))\n", true), (get, "print(block_on(http_get(\"http://a\")))\n", true)] {
        std::fs::write(&file, main_that_throws(&imports, &format!("{}unsafe:\n    print(accept(send(recv(1))), close(int32(3)))", body))).unwrap();
        patc("aarch64-edios", &file, &lib, &[]).unwrap();
        let bytes = std::fs::read(&lib).unwrap();
        let (members, index) = read_archive(&bytes);
        assert_eq!(members.iter().any(|(m, _)| m == "net.o"), net);
        for name in ["accept", "send", "recv"] {
            assert_eq!(index.iter().filter(|(n, _)| n == name).collect::<Vec<_>>(), [&(name.to_string(), "prog.o".to_string())]);
        }
        let (_, undefined) = read_object("prog.o", members.iter().find(|(m, _)| m == "prog.o").unwrap().1, object::Architecture::Aarch64);
        assert!(undefined.contains("close"));
        assert_eq!(undefined.contains("pat_net_close"), net);
        assert_eq!(["pat_net_accept", "pat_net_send", "pat_net_recv"].iter().all(|n| undefined.contains(*n)), body.contains("asks"));
        assert_eq!(undefined.iter().any(|n| n.starts_with("pat_net_") || n.starts_with("pat_sock_")), net);
    }
}

/// std.http gives what it gives on the host, in the interpreter and compiled
/// (tests/data/freestanding_http.pat, a client and its server): the methods,
/// the ways a body ends, redirects, errors, limits of time, downloads to a
/// file, forty requests side by side, tasks; however few bytes a call moves.
/// Each number is closed once. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_http_client_of_edios_answers_as_the_hosts() {
    let dir = Dir::new("edios_http");
    let file = root().join("tests/data/freestanding_http.pat");
    let src = std::fs::read_to_string(&file).unwrap();
    let edios = for_the_host(&dir.0, &src);
    let here = dir.0.join("here");
    let runs = |bin: &Path, args: &[&str], settings: &[(&str, &str)]| {
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        answer(Command::new("perl").args(["-e", "alarm 400; exec @ARGV"]).arg(bin).args(args).current_dir(&here).env("PAT_THREADS", "8").env("CLOCK", "real").env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied()), b"")
    };
    let want = runs(&on_the_host(&dir.0, &dir.0.join("p.pat")), &[], &[]);
    assert_eq!((want.1.as_str(), want.2), ("", Some(0)), "{}", want.0);
    for part in ["get: héllo!\n", "/chunked 200 100000 true\n", "again: 201 Some(POST) kept\n", "late: read: timed out\n", "nobody reads: write: timed out\n", "/long 200 0 true\n", "[40, 10, 10, 10, 10]\n", "[15, 15] [10, 10, 10]\n"] {
        assert!(want.0.contains(part), "{}: {}", part, want.0);
    }
    for args in [&["run", file.to_str().unwrap()][..], &["run", "--interp", file.to_str().unwrap()]] {
        assert_eq!(runs(Path::new(env!("CARGO_BIN_EXE_pat")), args, &[]), want, "{:?}", args);
    }
    let every: &[&[(&str, &str)]] = &[
        &[],
        &[("READ_MOST", "100"), ("WRITE_MOST", "77")],
        &[("CONNECT_LOOKS", "20"), ("READ_MOST", "4095")],
        &[("ACCEPT_FAILS_AT", "3")],
        &[("READ_FAILS_AT", "9"), ("READ_FAILS", "11")],
        &[("READ_FAILS_AT", "9"), ("READ_FAILS", "4")],
        &[("READY_FAILS_AT", "9"), ("READY_FAILS", "4")],
    ];
    for settings in every {
        assert_eq!(runs(&edios, &[], settings), want, "{:?}", settings);
    }
    let (out, trace, code) = runs(&edios, &[], &[("TRACE", "1")]);
    assert_eq!((out, code), (want.0.clone(), Some(0)));
    let files = calls_of(&trace, "open").iter().filter(|n| **n >= 0).count();
    let given: usize = ["connect", "listen", "accept"].iter().map(|c| calls_of(&trace, c).iter().filter(|n| **n >= 0).count()).sum();
    assert_eq!(calls_of(&trace, "close").iter().filter(|n| **n == 0).count(), given + files);
    assert!(given > 200 && files > 5, "{} {}", given, files);
    let checked = Dir::new("edios_http_asan");
    let Some(flags) = sanitized(&checked.0) else { return };
    let edios = built_for_the_host(&checked.0, &src, &[], flags);
    for settings in [every[0], every[1]] {
        let (out, err, code) = runs(&edios, &[], settings);
        assert!((&out, code) == (&want.0, Some(0)) && !err.contains("ERROR"), "{:?}, with the sanitizer: {}{}", settings, out, err);
    }
}

/// An https:// URL that leads nowhere, the program's own and a redirect's, and
/// any error of the system, is an IoError of the request, a connection that is
/// not made in time among them.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn an_error_of_an_http_client_of_edios_is_told() {
    let dir = Dir::new("edios_http_errors");
    let parts = "from std.fs import exists\nfrom std.http import http_get, http_request\nfrom std.net import listen\n\n\
        async def sends_on(l: Listener) -> str throws IoError:\n    \"\"\"Answer one request with a redirect.\n\n    l: a listener.\n    returns: nothing.\n    throws IoError: a socket failed.\n    \"\"\"\n    \
        c = await l.accept()\n    await c.read(1000)\n    await c.write(\"HTTP/1.1 302 Found\\r\\nLocation: HTTPS://no..name/b\\r\\n\\r\\n\")\n    return \"\"\n\n\
        async def says(url: str, most: int = 5, wait: float = 5.0) -> str throws IoError:\n    \"\"\"Ask.\n\n    url: whom.\n    most: how many redirects.\n    wait: how long.\n    returns: the error.\n    throws IoError: never.\n    \"\"\"\n    \
        try:\n        r = await http_request(\"GET\", url, to_file = \"out\", max_redirects = most, timeout = wait)\n        return f\"{r}\"\n    except IoError as e:\n        return e.message()\n\n\
        async def both(l: Listener, most: int) -> str throws IoError:\n    \"\"\"The client beside the server.\n\n    l: a listener.\n    most: how many redirects.\n    returns: what the client says.\n    throws IoError: a socket failed.\n    \"\"\"\n    \
        return \"\".join(await gather([says(f\"http://127.0.0.1:{l.port()}/\", most), sends_on(l)]))\n";
    let body = "for url in [\"https://no..name:8443/\", \"https://a:b\"]:\n    print(block_on(says(url)))\ntry:\n    block_on(http_get(\"https://no..name\"))\nexcept IoError as e:\n    print(e)\nprint(exists(\"out\"))\nl = listen(\"127.0.0.1\", 0)?\nprint(block_on(both(l, 5)), exists(\"out\"))\nprint(block_on(both(l, 0)))";
    let bin = for_the_host(&dir.0, &main_that_throws(parts, body));
    let here = dir.0.join("here");
    std::fs::create_dir_all(&here).unwrap();
    let run = |settings: &[(&str, &str)]| answer(Command::new("perl").args(["-e", "alarm 60; exec @ARGV"]).arg(&bin).current_dir(&here).env("CLOCK", "real").env("TRACE", "1").envs(settings.iter().copied()), b"");
    let (out, trace, code) = run(&[]);
    let want = "connect no..name:8443: No such file or directory (os error 2)\nhttp: bad port in URL: https://a:b\nIoError(\"connect no..name:443: No such file or directory (os error 2)\")\nfalse\nconnect no..name:443: No such file or directory (os error 2) false\nHttpResponse(302 Found)\n";
    assert_eq!((out.as_str(), code), (want, Some(0)), "{}", trace);
    // the two requests to its own listener, and those that lead nowhere
    assert_eq!(calls_of(&trace, "connect").len(), 5, "{}", trace);

    let body = "l = listen(\"127.0.0.1\", 0)?\nprint(block_on(says(f\"http://127.0.0.1:{l.port()}/\", wait = 0.05)).replace(str(l.port()), \"PORT\"))";
    let bin = for_the_host(&dir.0, &main_that_throws(parts, body));
    let run = |settings: &[(&str, &str)]| answer(Command::new("perl").args(["-e", "alarm 60; exec @ARGV"]).arg(&bin).current_dir(&here).env("CLOCK", "real").env("TRACE", "1").envs(settings.iter().copied()), b"");
    for (settings, text) in [
        (&[][..], "read: timed out"),
        (&[("CONNECT_LOOKS", "1000000")], "connect 127.0.0.1:PORT: Connection timed out (os error 110)"),
        (&[("MAKING_FAILS", "113")], "connect 127.0.0.1:PORT: No route to host (os error 113)"),
        (&[("CONNECT_FAILS", "24"), ("CONNECT_FAILS_AT", "1")], "connect 127.0.0.1:PORT: Too many open files (os error 24)"),
        (&[("WRITE_FAILS", "104"), ("WRITE_FAILS_AT", "1")], "write: Connection reset by peer (os error 104)"),
    ] {
        let (out, trace, code) = run(settings);
        assert_eq!((out, code), (format!("{}\n", text), Some(0)), "{:?}: {}", settings, trace);
        numbers_are_closed(&trace);
    }
}

/// The servers of tests/data/tls/edios_server.py while they run, and their
/// ports as it says them; None without python3.
struct Servers(std::process::Child, Vec<String>);

impl Servers {
    fn start() -> Option<Servers> {
        use std::io::BufRead;
        if !Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success()) {
            return None;
        }
        let mut server = Command::new("python3")
            .args(["-I", "edios_server.py"])
            .current_dir(root().join("tests/data/tls"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut ports = String::new();
        std::io::BufReader::new(server.stdout.take().unwrap()).read_line(&mut ports).unwrap();
        let ports: Vec<String> = ports.split_whitespace().map(str::to_string).collect();
        assert!(ports.len() > 10, "{:?}", ports);
        Some(Servers(server, ports))
    }
}

impl Drop for Servers {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// std.net's TLS and std.http's https:// on edios, where the client is pat's
/// own, against Python's ssl (tests/data/freestanding_tls.pat): what works
/// gives what it gives on the host with mbedTLS, however few bytes a call
/// moves; a server that is not believed, one that has no TLS 1.3 or no
/// X25519, a stream that is cut, and limits of time are errors that say so;
/// the authorities are those of /etc/ssl/cert.pem, read once, and of
/// `ca_file`. Each number is closed once. The address sanitizer finds nothing.
#[test]
#[cfg_attr(windows, ignore = "the system under these programs (tests/data/freestanding_sections.c) is POSIX's")]
fn the_tls_client_of_edios_answers_as_the_hosts() {
    let Some(servers) = Servers::start() else { return };
    let dir = Dir::new("edios_tls");
    let src = std::fs::read_to_string(root().join("tests/data/freestanding_tls.pat")).unwrap();
    // (clang takes longest: patc once for the two programs, and these at -O0)
    let edios = built_for_the_host(&dir.0, &src, &[], &["-O0"]);
    let checked = Dir::new("edios_tls_asan");
    for made in ["p.a.ll", "s.o.ll"] {
        std::fs::copy(dir.0.join(made), checked.0.join(made)).unwrap();
    }
    let with_the_sanitizer = {
        let dir = checked.0.clone();
        std::thread::spawn(move || sanitized(&dir).map(|flags| linked_for_the_host(&dir, &[], &[flags, &["-O0"]].concat())))
    };
    let data = root().join("tests/data/tls");
    let here = |f: &str| data.join(f).to_str().unwrap().to_string();
    let (ca, other) = (here("ca.pem"), here("other_ca.pem"));
    let run = |bin: &Path, what: &str, ca_file: &str, settings: &[(&str, &str)]| {
        let mut c = Command::new("perl");
        c.args(["-e", "alarm 300; exec @ARGV"]).arg(bin).args([what, ca_file]).args(&servers.1).current_dir(&dir.0);
        answer(c.env("PAT_THREADS", "8").env("CLOCK", "real").env("ASAN_OPTIONS", "detect_leaks=0").envs(settings.iter().copied()), b"")
    };

    let want = run(&on_the_host(&dir.0, &dir.0.join("p.pat")), "good", &ca, &[]);
    assert_eq!((want.1.as_str(), want.2), ("", Some(0)), "{}", want.0);
    for part in ["200 héllo true\n1000000 true\n300000 0\nPOST 200000 True\n", "read: timed out true\nafter\n", "OVER TLS true\n"] {
        assert!(want.0.contains(part), "{}: {}", part, want.0);
    }
    let few = [("READ_MOST", "100"), ("WRITE_MOST", "77")];
    for settings in [&[][..], &few, &[("CONNECT_LOOKS", "20"), ("READ_MOST", "4095")], &[("READ_FAILS_AT", "4"), ("READ_FAILS", "11")], &[("WRITE_FAILS_AT", "5"), ("WRITE_FAILS", "4")]] {
        assert_eq!(run(&edios, "good", &ca, settings), want, "{:?}", settings);
    }
    let (out, trace, code) = run(&edios, "good", &ca, &[("TRACE", "1")]);
    assert_eq!((out, code), (want.0.clone(), Some(0)));
    let given = |trace: &str, call: &str| calls_of(trace, call).iter().filter(|n| **n >= 0).count();
    let closes = calls_of(&trace, "close").iter().filter(|n| **n == 0).count();
    assert!(closes > 30 && closes == given(&trace, "connect") + given(&trace, "open"), "{}", closes);

    let bad = "tls localhost:other: certificate refused: the certificate is from an unknown authority\n\
        tls localhost:old: the server refused: it has no TLS 1.3 (70)\n\
        tls localhost:curve: the server refused: no common settings (40)\n\
        tls localhost:words: the server does not speak TLS\n\
        tls localhost:reset: Connection reset by peer (os error 104)\n\
        tls localhost:gone: the connection was cut\n\
        tls localhost:silent: handshake timed out\n\
        read: timed out\n\
        read: the connection was cut\n\
        tls 127.0.0.1:tls: certificate refused: the certificate is for another name\n\
        tls wrong.example: certificate refused: the certificate is for another name\n\
        write: timed out\n";
    for settings in [&[][..], &few] {
        assert_eq!(run(&edios, "bad", &ca, settings), (bad.to_string(), String::new(), Some(0)), "{:?}", settings);
    }

    // who is believed: the program's file besides the system's, which a
    // program that names one may do without
    let (none, words) = (dir.0.join("none.pem").to_str().unwrap().to_string(), here("edios_server.py"));
    let hello = "200 héllo".to_string();
    let missing = |file: &str| format!("tls localhost:tls: cannot read the CA file {}: No such file or directory (os error 2)", file);
    let useless = |file: &str| format!("tls localhost:tls: cannot read the CA file {}: it has no certificate of an authority that can be used", file);
    let unknown = "tls localhost:tls: certificate refused: the certificate is from an unknown authority".to_string();
    let system = "/etc/ssl/cert.pem";
    for (ca_file, authorities, text) in [
        ("", Some(&ca), &hello),
        ("", None, &missing(system)),
        ("", Some(&words), &useless(system)),
        ("", Some(&other), &unknown),
        (&ca, None, &hello),
        (&ca, Some(&other), &hello),
        (&other, Some(&ca), &hello),
        (&other, None, &unknown),
        (&none, Some(&ca), &missing(&none)),
        (&words, Some(&ca), &useless(&words)),
        (&here("server.pem"), None, &useless(&here("server.pem"))),
    ] {
        let set: Vec<(&str, &str)> = authorities.iter().map(|a| ("AUTHORITIES", a.as_str())).collect();
        assert_eq!(run(&edios, "ask", ca_file, &set), (format!("{}\n", text), String::new(), Some(0)), "{:?} {:?}", ca_file, authorities);
    }
    // the days of the certificates
    for (date, text) in [("1000000000000000000", "a certificate is not yet of its date"), ("4954521600000000000", "a certificate is past its date")] {
        let said = format!("tls localhost:tls: certificate refused: {}\n", text);
        assert_eq!(run(&edios, "ask", &ca, &[("DATE", date)]), (said, String::new(), Some(0)), "{}", date);
    }
    // nine connections, of futures and of tasks, read the system's once;
    // the program's own file is read for each
    let all = "[200 héllo, 200 héllo, 200 héllo, 200 héllo]\n[200 héllo, 200 héllo, 200 héllo, 200 héllo]\n200 héllo\n";
    for (ca_file, opened) in [("", 1), (ca.as_str(), 10)] {
        let (out, trace, code) = run(&edios, "twice", ca_file, &[("AUTHORITIES", &ca), ("TRACE", "1")]);
        assert_eq!((out.as_str(), code, given(&trace, "open")), (all, Some(0), opened), "{}", trace);
    }

    let Some(edios) = with_the_sanitizer.join().unwrap() else { return };
    for (what, text) in [("good", want.0.as_str()), ("bad", bad)] {
        let (out, err, code) = run(&edios, what, &ca, &[]);
        assert!((out.as_str(), code) == (text, Some(0)) && !err.contains("ERROR"), "{}, with the sanitizer: {}{}", what, out, err);
    }
}

/// The files of that client (runtime/std/tls13_*.pat) have the published
/// answers, on the host: each one's tests are in tests/data/tls13. No program
/// imports them.
#[test]
fn the_parts_of_the_tls_client_have_the_published_answers() {
    let dir = Dir::new("tls13");
    let (data, all) = (root().join("tests/data/tls13"), dir.0.join(format!("all{}", std::env::consts::EXE_SUFFIX)));
    let every = std::fs::read_to_string(data.join("all.pat")).unwrap();
    let mut panics: Vec<(String, String)> = Vec::new();
    for e in std::fs::read_dir(root().join("runtime/std")).unwrap() {
        let name = e.unwrap().file_name().to_str().unwrap().to_string();
        let Some(part) = name.strip_prefix("tls13_").and_then(|n| n.strip_suffix(".pat")) else { continue };
        let tests = std::fs::read_to_string(data.join(format!("{}_test.pat", part))).unwrap();
        let mut panic = None;
        for l in tests.lines() {
            if let Some(test) = l.strip_prefix("def test_").and_then(|l| l.split('(').next()) {
                assert!(every.contains(&format!("            {}_test.test_{}()\n", part, test)), "all.pat leaves out test_{} of {}", test, part);
                panics.extend(panic.take().map(|text: String| (format!("{}_test.test_{}", part, test), text)));
            }
            panic = panic.or(l.strip_prefix("@panics(\"").and_then(|l| l.strip_suffix("\")")).map(str::to_string));
        }
    }
    run(Command::new(env!("CARGO_BIN_EXE_patc")).arg(data.join("all.pat")).arg("-o").arg(&all));
    assert_eq!(run(Command::new(&all).arg("all").current_dir(&data)), "all passed\n");
    assert!(panics.len() > 5, "{:?}", panics);
    for (test, text) in panics {
        let (_, err, code) = answer(Command::new(&all).arg(&test).current_dir(&data), b"");
        assert!(code != Some(0) && err.contains(&text), "{}: {} ({:?})", test, err, code);
    }
    for name in ["tls13", "tls13_client"] {
        let (file, lib) = (dir.0.join("i.pat"), dir.0.join("i.a"));
        std::fs::write(&file, main_of(&format!("from std.{} import __tls13_take", name), "print(1)")).unwrap();
        let e = patc("aarch64-edios", &file, &lib, &[]).unwrap_err();
        assert!(e.contains(&format!("no std module `std.{}`", name)), "{}", e);
    }
}
