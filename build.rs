//! Build script: the C runtime compiled once for the in-process JIT of
//! `pat run` (PAT_JIT: the program's entry points come by address) and
//! linked into the `pat` binary only, whole and with its symbols
//! exported, so the code the JIT emits resolves them. `patc` keeps
//! compiling the same sources per program (it links native executables).

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/codegen/win_names.rs");
    // the source tree, where a build in the repository finds the
    // runtime's sources (src/codegen/mod.rs, pat_home); none for a
    // release archive's binaries (tools/dist.sh sets PAT_DIST), which
    // find them beside themselves
    println!("cargo:rerun-if-env-changed=PAT_DIST");
    let source_dir = if std::env::var_os("PAT_DIST").is_some() { String::new() } else { std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default() };
    println!("cargo:rustc-env=PAT_SOURCE_DIR={}", source_dir);
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if windows {
        // the main thread's stack as macOS and Linux give it: 8 MB
        let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
        println!("cargo:rustc-link-arg-bins={}", if msvc { "/STACK:8388608" } else { "-Wl,--stack,8388608" });
    }
    println!("cargo:rustc-check-cfg=cfg(pat_msvcrt)");
    if windows && links_msvcrt(&out) {
        println!("cargo:rustc-cfg=pat_msvcrt");
    }
    jit_runtime(&out, windows);
    // std.math's correctly rounded functions (CORE-MATH's, every .c file
    // under runtime/vendor/core-math/src) and runtime/c/math.c (a float32
    // element's): one static library linked into the crate, so the
    // interpreter (src/num.rs) and the JIT's code (by address,
    // src/codegen/clif.rs) call the very functions a compiled program
    // links. Compiled in parallel. Plain flags: PAT_CFLAGS's sanitizer
    // would need its runtime in every binary and test linking the crate.
    let cm_root = PathBuf::from("runtime/vendor/core-math/src");
    println!("cargo:rerun-if-changed={}", cm_root.display());
    println!("cargo:rerun-if-changed=runtime/c/math.c");
    println!("cargo:rerun-if-changed=runtime/c/erfinv.c");
    let mut cm_srcs = Vec::new();
    c_files(&cm_root, &mut cm_srcs);
    cm_srcs.sort();
    cm_srcs.push(PathBuf::from("runtime/c/math.c"));
    // std.math's erfinv, erfcinv, ndtr and ndtri (on CORE-MATH's erfc.c)
    cm_srcs.push(PathBuf::from("runtime/c/erfinv.c"));
    // the C library's regex_t layout, for the interpreter's std.re
    println!("cargo:rerun-if-changed=runtime/c/regex_layout.c");
    cm_srcs.push(PathBuf::from("runtime/c/regex_layout.c"));
    // Windows has neither a POSIX regex nor zlib: musl's (TRE) and zlib,
    // both vendored
    let tre = PathBuf::from("runtime/vendor/tre/src");
    if windows {
        for dir in ["runtime/c/tre", "runtime/c/win_fma.h", "runtime/vendor/tre", "runtime/vendor/zlib"] {
            println!("cargo:rerun-if-changed={}", dir);
        }
        for dir in ["runtime/c/tre", "runtime/vendor/tre/src", "runtime/vendor/zlib"] {
            c_files(std::path::Path::new(dir), &mut cm_srcs);
        }
    }
    let cm_lib = out.join("libpat_math.a");
    let mut cm_objs = Vec::new();
    let mut jobs = Vec::new();
    for (i, src) in cm_srcs.iter().enumerate() {
        let obj = out.join(format!("pat_math{}.o", i));
        let mut cmd = Command::new("cc");
        cmd.args(["-O2", "-fPIC", "-c"]).arg(src).arg("-o").arg(&obj);
        if windows {
            cmd.args(["-Iruntime/c/tre", "-Iruntime/vendor/tre/include"]);
            if src.starts_with(&tre) {
                cmd.args(["-include", "runtime/c/tre/prelude.h"]);
            } else {
                cmd.args(["-include", "runtime/c/win_fma.h"]);
            }
        }
        jobs.push((src.clone(), cmd));
        cm_objs.push(obj);
    }
    compile_bounded(jobs, "CORE-MATH");
    let _ = std::fs::remove_file(&cm_lib);
    let status = Command::new("ar").arg("rcs").arg(&cm_lib).args(&cm_objs).status().expect("cannot run ar");
    assert!(status.success(), "archiving CORE-MATH failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=pat_math");
    if windows {
        // `pat`'s C runtime takes zlib, TRE and the math from this library
        // too, and the C library's: after it on the link line (gcc_eh has the
        // thread-local variables of a gcc without Windows's own). The threads'
        // is linked in: its DLL is in the compiler's directory alone
        let of_c = ["-l:libpthread.a", "-lbcrypt", "-lws2_32", "-lcrypt32", "-lmingwex", "-lmingw32", "-lgcc_eh", "-lgcc", "-lmsvcrt", "-lkernel32"];
        for lib in [&["-Wl,--start-group", cm_lib.to_string_lossy().as_ref()], &of_c[..], &["-Wl,--end-group"]].concat() {
            println!("cargo:rustc-link-arg-bin=pat={}", lib);
        }
    } else {
        // std.gzip (the runtime's and the interpreter's)
        println!("cargo:rustc-link-lib=z");
        parquet_shim();
    }
    // the pat commit this binary was built from, so a project's
    // `[pat] commit` pin can be compared against it
    // (`PAT_BUILD_COMMIT` names it for a build outside a git checkout:
    // tools/dist_docker.sh's copy of the tree)
    println!("cargo:rerun-if-env-changed=PAT_BUILD_COMMIT");
    let commit = std::env::var("PAT_BUILD_COMMIT").ok().filter(|c| !c.is_empty()).or_else(|| Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "unknown".to_string());
    // rebuilt when the commit changes: HEAD (a checkout), the branch's
    // ref (a commit moves it, not HEAD) and packed-refs; each where git
    // keeps it (a worktree's .git is a file), and only an existing path
    // (cargo takes a missing one as changed on every build)
    let git_path = |p: &str| -> Option<String> {
        Command::new("git")
            .args(["rev-parse", "--git-path", p])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
    };
    let mut watch = vec!["HEAD".to_string(), "packed-refs".to_string()];
    if let Some(r) = Command::new("git")
        .args(["symbolic-ref", "-q", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
    {
        watch.push(r.trim().to_string());
    }
    for w in &watch {
        if let Some(path) = git_path(w) {
            if PathBuf::from(&path).exists() {
                println!("cargo:rerun-if-changed={}", path);
            }
        }
    }
    println!("cargo:rustc-env=PAT_BUILD_COMMIT={}", commit);
}

/// The flags of the C runtime on Windows: printf as C99 has it (msvcrt's
/// rounds a float's text otherwise), the vendored zlib and TRE, and `fma`
/// rounded once.
const WINDOWS_FLAGS: &[&str] = &["-D__USE_MINGW_ANSI_STDIO=1", "-Iruntime/c/tre", "-Iruntime/vendor/tre/include", "-Iruntime/vendor/zlib", "-include", "runtime/c/win_fma.h"];

// (WINDOWS_NAMES, WINDOWS_LONG)
include!("src/codegen/win_names.rs");

/// The C99 functions of MinGW's library, linked in, that Windows's own
/// library has not or rounds otherwise: the JIT's code finds these with
/// WINDOWS_NAMES' and the runtime's. Any other name is Windows's C
/// library's (src/interp/win.rs, `symbol`).
const WINDOWS_SAME_NAMES: &[&str] = &[
    "gzbuffer", "gzclose", "gzdopen", "gzerror", "gzread", "gzwrite", "regfree", "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "ceilf", "copysign", "cos", "cosh", "erf",
    "erfc", "exp", "exp2", "expm1", "fabs", "floor", "floorf", "fmax", "fmin", "fmod", "hypot", "lgamma", "log", "log10", "log1p", "log2", "nearbyint", "nearbyintf", "pow", "remainder", "rint",
    "rintf", "round", "roundf", "sin", "sinh", "sqrt", "tan", "tanh", "tgamma", "trunc", "truncf",
];

/// The C library's functions that the UCRT has in its headers and import
/// library alone, not by name in its DLL: src/interp/win.rs (`symbol`) takes
/// them from here for a program that declares one.
const WINDOWS_FORMATS: &[&str] = &["fprintf", "fscanf", "printf", "scanf", "snprintf", "sprintf", "sscanf", "vfprintf", "vprintf", "vsnprintf", "vsprintf"];

/// Whether the C compiler's programs have Windows's old C library,
/// msvcrt.dll, and not the UCRT: a MinGW-w64 gcc is made for one of them.
/// src/interp/win.rs takes the functions of the C library from the same.
fn links_msvcrt(out: &std::path::Path) -> bool {
    let src = out.join("pat_c_library.c");
    std::fs::write(&src, "#include <stdlib.h>\n#ifdef _UCRT\npat_has_the_ucrt\n#endif\n").expect("the C library's question");
    let said = Command::new("cc").args(["-E", "-P"]).arg(&src).output().expect("cannot run cc");
    assert!(said.status.success(), "the C library's question failed: {}", String::from_utf8_lossy(&said.stderr));
    !String::from_utf8_lossy(&said.stdout).contains("pat_has_the_ucrt")
}

/// The C source of `pat_win_symbol`, which gives a name's address: every
/// function and variable of the runtime's objects (Windows keeps no
/// symbol of an executable for `dlsym`'s part), and the names above.
fn windows_symbols(objs: &[PathBuf]) -> String {
    let listed = Command::new("nm").args(["-g", "--defined-only"]).args(objs).output().expect("cannot run nm");
    assert!(listed.status.success(), "nm failed on the runtime's objects");
    let mut names: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for line in String::from_utf8_lossy(&listed.stdout).lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [_, kind, name] = words[..] {
            // (a name with a dot is the compiler's own, a thread's variable)
            if "TDBRC".contains(kind) && !name.contains('.') {
                names.insert(name.to_string(), name.to_string());
            }
        }
    }
    names.extend(WINDOWS_NAMES.iter().chain(&[("fma", "pat_win_fma"), ("fmaf", "pat_win_fmaf")]).map(|(n, at)| (n.to_string(), at.to_string())));
    names.extend(WINDOWS_SAME_NAMES.iter().chain(WINDOWS_FORMATS).map(|n| (n.to_string(), n.to_string())));
    let mut src = String::from("#include <stddef.h>\n#include <string.h>\n");
    for at in names.values().collect::<std::collections::BTreeSet<_>>() {
        src.push_str(&format!("extern char at_{}[] __asm__(\"{}\");\n", at, at));
    }
    src.push_str("static const struct { const char *name; char *at; } names[] = {\n");
    for (n, at) in &names {
        src.push_str(&format!("    {{ \"{}\", at_{} }},\n", n, at));
    }
    // (sorted by bytes, as strcmp orders them)
    src.push_str("};\nvoid *pat_win_symbol(const char *name) {\n    size_t lo = 0, hi = sizeof names / sizeof names[0];\n    while (lo < hi) {\n        size_t mid = (lo + hi) / 2;\n        int c = strcmp(name, names[mid].name);\n        if (c == 0) return names[mid].at;\n        if (c < 0) hi = mid;\n        else lo = mid + 1;\n    }\n    return NULL;\n}\n");
    src
}

/// The C runtime for `pat`'s JIT, linked into the `pat` binary.
fn jit_runtime(out: &std::path::Path, windows: bool) {
    let mut srcs: Vec<PathBuf> = ["core.c", "dataframe.c", "platform.c", "pool.c", "executor.c", "green.c", "context.c", "generator.c", "gz_deflate.c", "gz_inflate.c"].iter().map(|f| PathBuf::from("runtime/c").join(f)).collect();
    if windows {
        srcs.extend(["runtime/c/win.c", "runtime/c/win_net.c", "runtime/c/win_proc.c", "runtime/c/win_certs.c", "runtime/c/win_refused.c"].map(PathBuf::from));
        println!("cargo:rerun-if-changed=runtime/c/win.h");
        println!("cargo:rerun-if-changed=runtime/c/win_own.h");
        println!("cargo:rerun-if-changed=runtime/c/win_jump.h");
    }
    for s in &srcs {
        println!("cargo:rerun-if-changed={}", s.display());
    }
    // PAT_CFLAGS (extra cc/link flags, e.g. -fsanitize=address) also
    // instruments the JIT runtime linked into `pat` itself, so `pat run`
    // and `pat test` run under the sanitizer too
    let extra = std::env::var("PAT_CFLAGS").unwrap_or_default();
    let extra: Vec<&str> = extra.split_whitespace().collect();
    println!("cargo:rerun-if-changed=runtime/c/internal.h");
    println!("cargo:rerun-if-changed=runtime/c/platform.h");
    println!("cargo:rerun-if-changed=runtime/c/tasks.h");
    println!("cargo:rerun-if-changed=runtime/c/green.h");
    println!("cargo:rerun-if-changed=runtime/c/context.h");
    println!("cargo:rerun-if-changed=runtime/c/text.h");
    // Ryu's sources, which core.c includes (runtime/vendor/ryu)
    println!("cargo:rerun-if-changed=runtime/vendor/ryu");
    // the C objects' minimum macOS (tools/dist.sh sets it)
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let lib = out.join("libpat_runtime_jit.a");
    let mut objs = Vec::new();
    for (i, src) in srcs.iter().enumerate() {
        let obj = out.join(format!("pat_runtime_jit{}.o", i));
        let status = Command::new("cc")
            .args(["-O2", "-fPIC", "-pthread", "-DPAT_LIB", "-DPAT_JIT", "-c"])
            .args(if windows { WINDOWS_FLAGS } else { &[] })
            .args(&extra)
            .arg(src)
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("cannot run cc to build the runtime");
        assert!(status.success(), "compiling {} for the JIT failed", src.display());
        objs.push(obj);
    }
    // std.net's TLS (runtime/c/tls.c over mbedTLS, runtime/vendor/mbedtls):
    // in the same archive, whole in `pat`, so the JIT's code and the
    // interpreter's FFI resolve its functions. The flags and the source
    // list are codegen's (src/codegen/mod.rs, MBEDTLS_SRC_DIRS,
    // mbedtls_flags), which compiles the same into a program's archive.
    // Windows has a table of the runtime's names besides (of mbedTLS's
    // objects, the last, tls.c's).
    let tls = tls_objects(out, windows);
    let named = objs.len();
    objs.extend(tls);
    if windows {
        let (src, obj) = (out.join("pat_win_symbols.c"), out.join("pat_win_symbols.o"));
        std::fs::write(&src, windows_symbols(&[&objs[..named], &objs[objs.len() - 1..]].concat())).expect("the runtime's symbols");
        let status = Command::new("cc").args(["-O2", "-fno-builtin", "-c"]).arg(&src).arg("-o").arg(&obj).status().expect("cannot run cc");
        assert!(status.success(), "compiling the runtime's symbols failed");
        objs.push(obj);
    }
    let _ = std::fs::remove_file(&lib);
    let mut ar = Command::new("ar");
    ar.arg("rcs").arg(&lib);
    for o in &objs {
        ar.arg(o);
    }
    let status = ar.status().expect("cannot run ar");
    assert!(status.success(), "archiving the JIT runtime failed");
    let lib_s = lib.to_string_lossy();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bin=pat=-Wl,-force_load,{}", lib_s);
        println!("cargo:rustc-link-arg-bin=pat=-Wl,-export_dynamic");
    } else if windows {
        // (the names' table brings the whole of it; main's library follows)
        println!("cargo:rustc-link-arg-bin=pat={}", lib_s);
        return;
    } else {
        println!("cargo:rustc-link-arg-bin=pat=-Wl,--whole-archive");
        println!("cargo:rustc-link-arg-bin=pat={}", lib_s);
        println!("cargo:rustc-link-arg-bin=pat=-Wl,--no-whole-archive");
        println!("cargo:rustc-link-arg-bin=pat=-rdynamic");
        println!("cargo:rustc-link-arg-bin=pat=-ldl");
        println!("cargo:rustc-link-arg-bin=pat=-lm");
    }
    println!("cargo:rustc-link-arg-bin=pat=-lpthread");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // std.net's TLS reads macOS's trust store
        println!("cargo:rustc-link-arg-bin=pat=-framework");
        println!("cargo:rustc-link-arg-bin=pat=Security");
        println!("cargo:rustc-link-arg-bin=pat=-framework");
        println!("cargo:rustc-link-arg-bin=pat=CoreFoundation");
    }
    for f in &extra {
        if f.starts_with("-fsanitize") || f.starts_with("-fno-sanitize") {
            println!("cargo:rustc-link-arg-bin=pat={}", f);
        }
    }
    // cargo links the binary with -nodefaultlibs, so the sanitizer's own
    // runtime is not pulled in: link it from clang's resource dir
    if extra.iter().any(|f| f.contains("fsanitize")) {
        if let Ok(out) = Command::new("clang").args(["-print-resource-dir"]).output() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let rt = format!("{}/lib/darwin", dir);
            if std::path::Path::new(&rt).exists() {
                println!("cargo:rustc-link-arg-bin=pat=-L{}", rt);
                println!("cargo:rustc-link-arg-bin=pat=-Wl,-rpath,{}", rt);
                println!("cargo:rustc-link-arg-bin=pat=-lclang_rt.asan_osx_dynamic");
                println!("cargo:rustc-link-arg-bin=pat=-lclang_rt.ubsan_osx_dynamic");
            }
        }
    }
}

/// mbedTLS's sources (the directories src/codegen/mod.rs's
/// MBEDTLS_SRC_DIRS names) and runtime/c/tls.c compiled for `pat`, in
/// parallel: their objects.
fn tls_objects(out: &std::path::Path, windows: bool) -> Vec<PathBuf> {
    const SRC_DIRS: &[&str] = &["library", "tf-psa-crypto/core", "tf-psa-crypto/drivers/builtin/src", "tf-psa-crypto/dispatch", "tf-psa-crypto/extras", "tf-psa-crypto/platform", "tf-psa-crypto/utilities"];
    const INCLUDE_DIRS: &[&str] = &[
        "include",
        "library",
        "tf-psa-crypto/include",
        "tf-psa-crypto/drivers/builtin/include",
        "tf-psa-crypto/core",
        "tf-psa-crypto/drivers/builtin/src",
        "tf-psa-crypto/dispatch",
        "tf-psa-crypto/extras",
        "tf-psa-crypto/platform",
        "tf-psa-crypto/utilities",
    ];
    let base = PathBuf::from("runtime/vendor/mbedtls");
    println!("cargo:rerun-if-changed={}", base.display());
    println!("cargo:rerun-if-changed=runtime/c/tls.c");
    println!("cargo:rerun-if-changed=runtime/c/pat_tls_config.h");
    let mut srcs = Vec::new();
    for d in SRC_DIRS {
        let mut v: Vec<PathBuf> = std::fs::read_dir(base.join(d)).expect("runtime/vendor/mbedtls").flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "c")).collect();
        v.sort();
        srcs.extend(v);
    }
    srcs.push(PathBuf::from("runtime/c/tls.c"));
    let mut flags: Vec<String> = vec!["-O2".into(), "-fPIC".into(), "-pthread".into()];
    flags.extend(INCLUDE_DIRS.iter().map(|d| format!("-I{}", base.join(d).display())));
    flags.push("-Iruntime/c".into());
    flags.push("-DMBEDTLS_USER_CONFIG_FILE=\"pat_tls_config.h\"".into());
    flags.push("-DTF_PSA_CRYPTO_USER_CONFIG_FILE=\"pat_tls_config.h\"".into());
    if windows {
        flags.extend(WINDOWS_FLAGS.iter().map(|f| f.to_string()));
    }
    let mut objs = Vec::new();
    let mut jobs = Vec::new();
    for (i, src) in srcs.iter().enumerate() {
        let obj = out.join(format!("pat_tls{}.o", i));
        let mut cmd = Command::new("cc");
        cmd.args(&flags).arg("-c").arg(src).arg("-o").arg(&obj);
        jobs.push((src.clone(), cmd));
        objs.push(obj);
    }
    compile_bounded(jobs, "mbedTLS");
    objs
}

/// The .c files under a directory, at any depth.
/// std.parquet's shim (runtime/parquet-shim, its own cargo workspace and
/// target directory): built with pat, so `patc` links and `pat run` loads
/// a shim as new as its sources (src/codegen/mod.rs, shim_file, takes it
/// from runtime/parquet-shim/target/release, and builds it there itself
/// when it is missing or stale). Rebuilt when its sources change. A
/// failure (no network for its crates, say) leaves pat built: a warning,
/// and patc's own build of the shim reports the error when a program
/// uses std.parquet.
fn parquet_shim() {
    for f in ["Cargo.toml", "Cargo.lock", "src/lib.rs"] {
        println!("cargo:rerun-if-changed=runtime/parquet-shim/{}", f);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut cmd = Command::new(cargo);
    cmd.args(["build", "--release", "--manifest-path", "runtime/parquet-shim/Cargo.toml"]);
    // the outer build's settings are not the shim's: its own target
    // directory and the host's flags
    for v in ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET", "CARGO_BUILD_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "RUSTDOCFLAGS", "CARGO_ENCODED_RUSTDOCFLAGS"] {
        cmd.env_remove(v);
    }
    // cargo's directives are read on this script's stdout: the shim
    // build's output goes to stderr
    cmd.stdout(std::io::stderr());
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => println!("cargo:warning=building runtime/parquet-shim (std.parquet's shim) failed ({}): patc builds it when a program uses std.parquet", s),
        Err(e) => println!("cargo:warning=cannot run cargo to build runtime/parquet-shim: {}", e),
    }
}

/// Run the compiles, as many at once as cargo gives this script jobs
/// (NUM_JOBS; the cores without it): hundreds of sources do not start
/// hundreds of compilers. A failure fails the build, naming the source.
fn compile_bounded(jobs: Vec<(PathBuf, Command)>, what: &str) {
    let cap = std::env::var("NUM_JOBS").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get())).max(1);
    let mut running: std::collections::VecDeque<(PathBuf, std::process::Child)> = std::collections::VecDeque::new();
    let wait = |(src, mut child): (PathBuf, std::process::Child)| {
        let status = child.wait().expect("cc");
        assert!(status.success(), "compiling {} failed", src.display());
    };
    for (src, mut cmd) in jobs {
        if running.len() >= cap {
            wait(running.pop_front().unwrap());
        }
        let child = cmd.spawn().unwrap_or_else(|e| panic!("cannot run cc to build {}: {}", what, e));
        running.push_back((src, child));
    }
    for r in running {
        wait(r);
    }
}

/// The C files under a directory, its subdirectories' too; a directory
/// that cannot be read fails the build (an empty math library would
/// link nothing in its place).
fn c_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {}", dir.display(), e));
    for e in entries {
        let e = e.unwrap_or_else(|e| panic!("cannot read {}: {}", dir.display(), e));
        let p = e.path();
        if p.is_dir() {
            c_files(&p, out);
        } else if p.extension().map_or(false, |x| x == "c") {
            out.push(p);
        }
    }
}
