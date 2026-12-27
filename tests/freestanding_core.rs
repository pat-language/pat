//! The runtime's core (runtime/c/core.c) compiles for a target without an
//! operating system and needs only the functions
//! runtime/c/freestanding/symbols.txt lists: the symbols its object leaves
//! undefined are the list's, no more and no fewer.

use cranelift_object::object::{self, Object, ObjectSymbol};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGETS: [&str; 2] = ["aarch64-none-elf", "x86_64-none-elf"];
const LIST: &str = "runtime/c/freestanding/symbols.txt";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn compile(cc: &str, target: &str, src: &Path, obj: &Path) -> Result<(), String> {
    let out = Command::new(cc)
        .arg(format!("--target={}", target))
        .args(["-ffreestanding", "-nostdlibinc", "-DPAT_FREESTANDING", "-O2", "-fno-stack-protector", "-Werror=implicit-function-declaration"])
        .arg("-I")
        .arg(root().join("runtime/c/freestanding"))
        .arg("-c")
        .arg(src)
        .arg("-o")
        .arg(obj)
        .output()
        .map_err(|e| format!("{}: {}", cc, e))?;
    if out.status.success() && obj.exists() {
        return Ok(());
    }
    Err(format!("{}: {}", cc, String::from_utf8_lossy(&out.stderr)))
}

/// A clang that compiles for `target`: CC when it is one, else the PATH's
/// `clang`, else `cc`. The check does not pass without one.
fn clang_for(target: &str, dir: &Path) -> String {
    let probe = dir.join("probe.c");
    std::fs::write(&probe, "#include <stdint.h>\nint64_t probe(void) { return 1; }\n").unwrap();
    let mut tried = Vec::new();
    for cc in std::env::var("CC").ok().into_iter().filter(|c| !c.is_empty()).chain(["clang".to_string(), "cc".to_string()]) {
        match compile(&cc, target, &probe, &dir.join("probe.o")) {
            Ok(()) => return cc,
            Err(e) => tried.push(e),
        }
    }
    panic!(
        "no C compiler here compiles for {}: install clang (macOS: `xcode-select --install`; Debian and Ubuntu: `apt-get install clang`), or set CC to a clang\n{}",
        target,
        tried.join("\n")
    );
}

/// The symbols the object of core.c leaves undefined.
fn needed(target: &str, dir: &Path) -> BTreeSet<String> {
    let obj: PathBuf = dir.join(format!("{}.o", target));
    let cc = clang_for(target, dir);
    if let Err(e) = compile(&cc, target, &root().join("runtime/c/core.c"), &obj) {
        panic!("runtime/c/core.c does not compile for {} (it includes only what runtime/c/freestanding has):\n{}", target, e);
    }
    let bytes = std::fs::read(&obj).unwrap();
    let file = object::File::parse(&*bytes).expect("an ELF object");
    assert!(file.symbols().any(|s| s.is_definition() && s.name() == Ok("pat_core_init")), "{}: no pat_core_init in the object", target);
    file.symbols().filter(|s| s.is_undefined()).map(|s| s.name().unwrap().to_string()).filter(|n| !n.is_empty()).collect()
}

#[test]
fn the_core_needs_the_listed_symbols_only() {
    let text = std::fs::read_to_string(root().join(LIST)).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let listed: BTreeSet<String> = lines.iter().map(|l| l.to_string()).collect();
    assert_eq!(listed.len(), lines.len(), "{}: a symbol is listed twice", LIST);

    let dir = std::env::temp_dir().join(format!("pat_freestanding_core_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut wrong = String::new();
    for target in TARGETS {
        let needed = needed(target, &dir);
        for s in needed.difference(&listed) {
            wrong += &format!("{}: core.c needs `{}`, which the list does not have\n", target, s);
        }
        for s in listed.difference(&needed) {
            wrong += &format!("{}: core.c does not need `{}`, which the list has\n", target, s);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        wrong.is_empty(),
        "{}: the runtime's core and its list of outside symbols differ\n{}A function of the system goes behind a function of runtime/c/platform.c; the list changes only when every target without an operating system is to provide the symbol (or no longer).",
        LIST,
        wrong
    );
}
