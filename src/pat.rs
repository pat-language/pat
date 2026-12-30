//! pat — the pat interpreter.
//!
//! `pat run` checks the program (types, borrows, docstrings), compiles
//! it in memory with the Cranelift backend and runs it in this process,
//! against the C runtime linked into `pat` (build.rs). `pat run
//! --interp` interprets the lowered MIR instead: the reference
//! semantics, the only implementation that does not share the C
//! runtime. The REPL interprets each snippet's MIR against the
//! session's state.
//!
//! usage:
//!   pat run <file.pat> [args]   compile a file in memory and run it
//!   pat run --interp <file.pat> [args]   interpret it instead
//!   pat run --link <lib> <file.pat>      load a shared library first (its
//!                                        symbols serve `extern "C"`)
//!   pat run [args]              run the project's entry (pat.toml)
//!   pat new <name>              scaffold a project (pat.toml, src/main.pat, tests/)
//!   pat build [--release]       compile the project to target/<name>
//!   pat check                   check the project (types, borrows, docstrings)
//!   pat fmt                     format the project's .pat files in place
//!   pat test [--interp] [files]  run the `test_*` functions (the project's
//!                               files, or the given ones)
//!   pat fetch                   resolve, lock and fetch the git dependencies
//!   pat update [name]           the branches' tips again, or raise <name>'s tag
//!   pat audit [--json] [--deny caps] [--diff OLD_LOCK]  what the project
//!                               and its dependencies can do (offline)
//!   --offline (or PAT_OFFLINE=1)  any fetch the command needs is an error
//!   pat                         interactive REPL (each snippet compiled
//!                               in memory and run against the session)
//!   pat repl                    same as above
//!   pat repl --interp           the REPL on the interpreter

#[cfg(windows)]
use patc::interp::win;
use patc::interp::{Interp, Signal};
use patc::project;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: pat run [--interp] <file.pat> [args] | pat run [--interp] [args] | pat new <name> | pat build [--release] [--web] | pat check | pat fmt | pat test [--interp] [files] | pat fetch | pat update [name] | pat audit [--json] [--deny caps] [--diff OLD_LOCK] | pat [repl] | pat kernel (--offline: no fetching)";

/// What the C runtime linked into `pat` gives (build.rs).
#[cfg(unix)]
extern "C" {
    /// The runtime's entry for a program compiled in memory (platform.c,
    /// PAT_JIT): the registrations, `main`, an escaping error reported,
    /// every task drained.
    fn pat_jit_run(
        init: *const u8,
        main: *const u8,
        throws: i64,
        argc: i32,
        argv: *const *const std::os::raw::c_char,
    ) -> i32;
    /// A REPL snippet compiled in memory: its registrations, then its
    /// statements; a panic is reported (returns 1) and the session goes on.
    fn pat_jit_repl(init: *const u8, main: *const u8) -> i32;
    fn pat_global_find(name: *const std::os::raw::c_char) -> *mut std::ffi::c_void;
    fn pat_global_set(name: *const std::os::raw::c_char, value: *mut std::ffi::c_void);
    fn pat_clone(v: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn pat_retain(v: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn pat_release(v: *mut std::ffi::c_void);
    fn pat_display(v: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn pat_str_cstr(v: *mut std::ffi::c_void) -> *const std::os::raw::c_char;
    fn pat_value_encode(v: *mut std::ffi::c_void, out: *mut *mut u8, len: *mut i64) -> i64;
    fn pat_value_decode(p: *const u8, len: i64) -> *mut std::ffi::c_void;
    fn free(p: *mut std::ffi::c_void);
    /// `pat test`: the number of the test a forked child runs
    /// (runtime/c/platform.c; the file's generated `main` reads it)
    fn pat_set_test_case(n: i64);
    /// the test expects a panic whose message contains the text
    /// (runtime/c/platform.c)
    fn pat_expect_panic(text: *const std::os::raw::c_char);
    fn pat_test_panicked(message: *const std::os::raw::c_char) -> i32;
    /// the end of a test without a panic: a failure, if it expects one
    fn pat_test_end();
    fn fork() -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn dup2(from: i32, to: i32) -> i32;
    fn fflush(f: *mut std::ffi::c_void) -> i32;
    fn _exit(code: i32) -> !;
}

/// Windows has no JIT and no C runtime yet: what `pat test --interp` asks
/// of the runtime for a test that expects a panic, as platform.c does it.
#[cfg(windows)]
mod expected {
    use std::ffi::{c_char, CStr};
    use std::sync::Mutex;

    static TEXT: Mutex<Option<String>> = Mutex::new(None);

    extern "C" {
        fn atexit(f: extern "C" fn()) -> i32;
        fn _exit(code: i32) -> !;
    }

    fn take() -> Option<String> {
        TEXT.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn unexpected_end(expected: &str, what: &str) -> ! {
        eprintln!("expected a panic whose message contains \"{}\": {}", expected, what);
        unsafe { _exit(1) }
    }

    /// Any end of the process but that panic's is a failure.
    extern "C" fn test_end() {
        if let Some(expected) = take() {
            unexpected_end(&expected, "the test ended without it");
        }
    }

    pub unsafe fn pat_expect_panic(text: *const c_char) {
        *TEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(CStr::from_ptr(text).to_string_lossy().into_owned());
        atexit(test_end);
    }

    /// The panic that ends the test: does its message hold the text?
    pub unsafe fn pat_test_panicked(message: *const c_char) -> i32 {
        let Some(expected) = take() else { return 0 };
        if !CStr::from_ptr(message).to_string_lossy().contains(&expected) {
            unexpected_end(&expected, "the panic says something else");
        }
        1
    }
}

#[cfg(windows)]
use expected::{pat_expect_panic, pat_test_panicked};

/// Why a command line cannot be served on Windows, where only the
/// interpreter runs programs; None for one that can.
#[cfg(windows)]
fn refused(args: &[String]) -> Option<String> {
    let interp = |command: &str| Some(format!("{}: use `{} --interp`", win::unsupported_text(&format!("`{}` without `--interp`", command)), command));
    match args.first().map(|s| s.as_str()) {
        Some("run") => {
            // the options before the file (`main`'s own reading of them)
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--interp" => return None,
                    "--link" => i += 1,
                    _ => break,
                }
                i += 1;
            }
            interp("pat run")
        }
        Some("test") if !args.iter().any(|a| a == "--interp") => interp("pat test"),
        Some("repl") if args.get(1).map_or(false, |a| a == "--interp") => None,
        Some("repl") | None => interp("pat repl"),
        Some("build") => Some(format!("{}: run the program with `pat run --interp`", win::unsupported_text("`pat build`"))),
        Some("kernel") => Some(win::unsupported_text("`pat kernel`")),
        _ => None,
    }
}

/// The runtime linked into `pat`, for the notebook engine.
#[cfg(unix)]
fn notebook_runtime() -> patc::notebook::Runtime {
    patc::notebook::Runtime {
        run: |i, m| unsafe { pat_jit_repl(i, m) },
        global_find: pat_global_find,
        global_set: pat_global_set,
        clone: pat_clone,
        retain: pat_retain,
        release: pat_release,
        display: pat_display,
        str_cstr: pat_str_cstr,
        encode: pat_value_encode,
        decode: pat_value_decode,
        free,
    }
}

fn main() -> ExitCode {
    #[cfg(windows)]
    patc::interp::win::no_error_report();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // --offline, before a program's file and its arguments
    if let Some(k) = args.iter().take_while(|a| !a.ends_with(".pat")).position(|a| a == "--offline") {
        args.remove(k);
        patc::deps::set_offline();
    }
    #[cfg(windows)]
    if let Some(why) = refused(&args) {
        eprintln!("error: {}", why);
        return ExitCode::FAILURE;
    }
    match args.first().map(|s| s.as_str()) {
        Some("run") => {
            // options before the file: --interp, --link <lib> (repeatable)
            let mut interp = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--interp" => interp = true,
                    "--link" if i + 1 < args.len() => {
                        i += 1;
                        if let Err(e) = link_library(&args[i]) {
                            eprintln!("error: {}", e);
                            return ExitCode::FAILURE;
                        }
                    }
                    "--link" => {
                        eprintln!("error: --link requires a library name");
                        return ExitCode::FAILURE;
                    }
                    _ => break,
                }
                i += 1;
            }
            let rest = &args[i..];
            match rest.first() {
            Some(f) if f.ends_with(".pat") => {
                let found = match project::find_project(Path::new(f)) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("{}", e);
                        return ExitCode::FAILURE;
                    }
                };
                if let Some(p) = found {
                    if !fetch_deps(&p) {
                        return ExitCode::FAILURE;
                    }
                }
                run_file_stacked(Some(f), &rest[1..], interp, None)
            }
            _ => match current_project() {
                Some(p) => {
                    if !fetch_deps(&p) {
                        return ExitCode::FAILURE;
                    }
                    let entry = p.root.join(&p.entry).to_string_lossy().to_string();
                    run_file_stacked(Some(&entry), rest, interp, None)
                }
                None => {
                    eprintln!("{}", USAGE);
                    ExitCode::FAILURE
                }
            },
            }
        }
        Some("new") => cmd_new(args.get(1)),
        Some("build") => cmd_build(&args[1..]),
        Some("check") => cmd_check(),
        Some("audit") => cmd_audit(&args[1..]),
        Some("fmt") => cmd_fmt(),
        Some("fetch") => cmd_fetch(),
        Some("update") => cmd_update(args.get(1)),
        Some("test") => cmd_test(&args[1..]),
        Some("repl") if args.get(1).map(|a| a == "--interp").unwrap_or(false) => patc::repl::run(patc::repl::Backend::Interp),
        #[cfg(unix)]
        Some("kernel") => patc::notebook::kernel(notebook_runtime()),
        #[cfg(unix)]
        Some("repl") | None => patc::repl::run(patc::repl::Backend::Jit(&|init, main| unsafe { pat_jit_repl(init, main) })),
        _ => {
            eprintln!("{}", USAGE);
            ExitCode::FAILURE
        }
    }
}

/// The project of the current directory (the nearest pat.toml above).
fn current_project() -> Option<project::Project> {
    let cwd = std::env::current_dir().ok()?;
    match project::find_project(&cwd) {
        Ok(Some(p)) => Some(p),
        Ok(None) => {
            eprintln!("error: no pat.toml here or above (run `pat new <name>` to create a project)");
            None
        }
        Err(e) => {
            eprintln!("{}", e);
            None
        }
    }
}

/// A project's git dependencies resolved, locked and in the cache
/// (spec/tooling.md, "Git dependencies"); false (reported) on an error.
fn fetch_deps(p: &project::Project) -> bool {
    match patc::deps::prepare(p) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("{}", e);
            false
        }
    }
}

/// `pat fetch`: resolve, lock and fetch every git dependency, no build.
fn cmd_fetch() -> ExitCode {
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    if !fetch_deps(&p) {
        return ExitCode::FAILURE;
    }
    match patc::deps::read_lock(&p.root) {
        Ok(Some(l)) => println!("{}: {} package(s) locked in {}", p.name, l.packages.len(), patc::deps::LOCK),
        _ => println!("{}: no git dependencies", p.name),
    }
    ExitCode::SUCCESS
}

/// `pat update`: the branches' tips again; `pat update <name>`: the
/// dependency's tag raised to its newest release of the same major.
fn cmd_update(name: Option<&String>) -> ExitCode {
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    match patc::deps::update(&patc::deps::Ctx::new(), &p, name.map(|n| n.as_str())) {
        Ok(changes) => {
            if changes.is_empty() {
                println!("{}: up to date", p.name);
            }
            for c in changes {
                println!("{}", c);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

/// The build options of a project's `[build]` section (pat.toml), as the
/// defaults for `pat build` / `pat run` (CLI flags override).
fn project_build_opts(p: &project::Project) -> patc::codegen::BuildOptions {
    let b = &p.build;
    patc::codegen::BuildOptions {
        lib: b.lib,
        link: b.link.clone(),
        pymodule: b.pymodule,
        wasm: b.target.as_deref() == Some("wasm"),
        web: b.web,
        no_overflow_checks: b.no_overflow_checks,
        cflags: b.cflags.clone(),
        link_args: Vec::new(),
        target: None,
        freestanding: None,
        platform: false,
    }
}

/// A project's `[pat] commit` pin against this binary's build commit: a
/// mismatch is a warning (the pin may be a short hash).
fn warn_commit_pin(p: &project::Project) {
    let Some(pin) = &p.pat_commit else { return };
    let build = patc::BUILD_COMMIT;
    if build != "unknown" && !build.starts_with(pin.as_str()) && !pin.starts_with(build) {
        eprintln!(
            "warning: {}: [pat] commit pins {} but this pat is {} (build it from that commit to check against)",
            p.root.join(project::MANIFEST).display(),
            pin,
            build
        );
    }
}

fn cmd_new(name: Option<&String>) -> ExitCode {
    let Some(name) = name else {
        eprintln!("usage: pat new <name>");
        return ExitCode::FAILURE;
    };
    // on Windows a path (`C:\src\geo`) names its package by its last part
    let package = if cfg!(windows) { Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or(name) } else { name };
    match project::new_project(Path::new(name), package) {
        Ok(()) => {
            println!("created {}/ (pat.toml, src/main.pat, tests/, .gitignore)", name);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

fn cmd_build(args: &[String]) -> ExitCode {
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    warn_commit_pin(&p);
    if !fetch_deps(&p) {
        return ExitCode::FAILURE;
    }
    // CLI flags override the manifest's [build] defaults
    let mut release = false;
    let mut opts = project_build_opts(&p);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" => release = true,
            "--no-overflow-checks" => opts.no_overflow_checks = true,
            "--lib" => opts.lib = true,
            "--pymodule" => opts.pymodule = true,
            "--web" => opts.web = true,
            "--link" => {
                i += 1;
                match args.get(i) {
                    Some(l) => opts.link.push(l.clone()),
                    None => {
                        eprintln!("error: --link requires a library name");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--target" => {
                i += 1;
                let Some(t) = args.get(i) else {
                    eprintln!("error: --target requires a target ({})", patc::codegen::target_names());
                    return ExitCode::FAILURE;
                };
                if let Err(e) = opts.set_target(t) {
                    eprintln!("error: {}", e);
                    return ExitCode::FAILURE;
                }
            }
            other => {
                eprintln!("error: unknown build option '{}'", other);
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }
    release = release || p.build.release;
    // the packages' native libraries, built and linked
    match project::natives(&p) {
        Ok(ns) => {
            for n in ns {
                let built = match &opts.target {
                    Some(t) => n.build_for(t).map(|a| n.link_args_for(&a, t)),
                    None => n.build().map(|(a, _)| n.link_args(&a)),
                };
                match built {
                    Ok(args) => opts.link_args.extend(args),
                    Err(e) => {
                        eprintln!("error: {}", e);
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
        Err(e) => {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
    }
    let entry = p.root.join(&p.entry);
    // a cross build beside the host's: target/<triple>/release
    let mut out_dir: PathBuf = p.root.join("target");
    if let Some(t) = &opts.target {
        out_dir = out_dir.join(&t.triple);
    }
    if let Some(t) = &opts.freestanding {
        out_dir = out_dir.join(t.dir);
        release = true;
    }
    let out_dir = out_dir.join(if release { "release" } else { "debug" });
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("error: cannot create {}: {}", out_dir.display(), e);
        return ExitCode::FAILURE;
    }
    // a target without an operating system: a static library
    let out = out_dir.join(if opts.freestanding.is_some() { format!("{}.a", p.name) } else { p.name.clone() });
    let result = if release {
        patc::codegen::compile_release_path_with(&entry, &out, &opts)
    } else {
        patc::codegen::compile_path_with(&entry, &out, &opts)
    };
    match result {
        Ok(()) => {
            println!("built {}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", patc::codegen::build_error_report(&entry.to_string_lossy(), &e));
            ExitCode::FAILURE
        }
    }
}

/// `pat audit`: the capabilities the project and each dependency use,
/// what runs at their build (spec/tooling.md, "Auditing dependencies").
/// Offline: nothing is fetched, built or run. `--deny caps` fails (exit
/// 1) when a dependency uses one; `--diff OLD_LOCK` shows only what each
/// package gained or lost since that lock.
fn cmd_audit(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut deny: Vec<patc::audit::Cap> = Vec::new();
    let mut old: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--deny" => {
                i += 1;
                let Some(list) = args.get(i) else {
                    eprintln!("error: --deny requires a list of capabilities ({})", patc::audit::Cap::ALL.iter().map(|c| c.name()).collect::<Vec<_>>().join(","));
                    return ExitCode::FAILURE;
                };
                for name in list.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    match patc::audit::Cap::parse(name) {
                        Some(c) => deny.push(c),
                        None => {
                            eprintln!("error: unknown capability `{}` (one of {})", name, patc::audit::Cap::ALL.iter().map(|c| c.name()).collect::<Vec<_>>().join(", "));
                            return ExitCode::FAILURE;
                        }
                    }
                }
            }
            "--diff" => {
                i += 1;
                let Some(f) = args.get(i) else {
                    eprintln!("error: --diff requires the old pat.lock's path");
                    return ExitCode::FAILURE;
                };
                old = Some(f.clone());
            }
            other => {
                eprintln!("error: unknown audit option '{}'", other);
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }
    patc::deps::set_offline();
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    let report = match patc::audit::audit(&p, None) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {}", e);
            return ExitCode::FAILURE;
        }
    };
    if let Some(path) = old {
        let lock = match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| patc::deps::Lock::parse(&t)) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("error: {}: {}", path, e);
                return ExitCode::FAILURE;
            }
        };
        let before = match patc::audit::audit(&p, Some(lock)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("error: {}: {}", path, e);
                return ExitCode::FAILURE;
            }
        };
        let changes = patc::audit::diff(&before, &report);
        if json {
            println!("{}", serde_json::to_string_pretty(&patc::audit::diff_json(&changes)).unwrap_or_default());
        } else {
            print!("{}", patc::audit::diff_text(&changes));
        }
    } else if json {
        println!("{}", serde_json::to_string_pretty(&patc::audit::json(&report)).unwrap_or_default());
    } else {
        print!("{}", patc::audit::text(&report));
    }
    let denied = patc::audit::denied(&report, &deny);
    if !denied.is_empty() {
        for (pkg, cap, what) in &denied {
            eprintln!("denied: {} uses {}: {}", pkg, cap.name(), what);
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn cmd_check() -> ExitCode {
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    warn_commit_pin(&p);
    if !fetch_deps(&p) {
        return ExitCode::FAILURE;
    }
    let entry = p.root.join(&p.entry);
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let Some(modules) = check_program(&entry, &mut seen) else { return ExitCode::FAILURE };
    // the project's other files (tests/, scripts, modules the entry does
    // not import): each checked as its own program, as `pat test` and
    // `pat run file.pat` load it
    let mut others = 0;
    let mut failed = false;
    // a file of a project nested in this one (tests/, a conformance
    // harness with its own pat.toml) loads with that project's
    // dependencies: resolve and fetch them once, as for this one
    let mut prepared: HashSet<PathBuf> = HashSet::new();
    prepared.insert(patc::paths::canonical_or_same(&p.root));
    for f in project::project_files(&p) {
        if seen.contains(&patc::paths::canonical_or_same(&f)) {
            continue;
        }
        // a broken manifest: reported by the check below, which loads it
        if let Some(q) = f.parent().and_then(|d| project::find_project(d).ok().flatten()) {
            let root = patc::paths::canonical_or_same(&q.root);
            if prepared.insert(root) && !fetch_deps(&q) {
                failed = true;
                continue;
            }
        }
        others += 1;
        failed |= check_program(&f, &mut seen).is_none();
    }
    if failed {
        return ExitCode::FAILURE;
    }
    if others == 0 {
        println!("{}: checked OK ({} module(s))", p.name, modules);
    } else {
        println!("{}: checked OK ({} module(s)) and {} other file(s)", p.name, modules, others);
    }
    ExitCode::SUCCESS
}

/// Load, lint, link and check the program of one entry file, reporting
/// its errors; its modules' paths join `seen` (a module already in
/// `seen` is not linted again). The number of its modules, or None when
/// it failed.
fn check_program(entry: &Path, seen: &mut HashSet<PathBuf>) -> Option<usize> {
    let program = match patc::modules::load_program_auto(entry, &|_| None) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            return None;
        }
    };
    let mut failed = false;
    for m in &program.modules {
        if !seen.insert(patc::paths::canonical_or_same(&m.path)) {
            continue;
        }
        let path = m.path.to_string_lossy().to_string();
        if patc::lint::report_all(&path, &patc::lint::check_module(&m.ast)) {
            failed = true;
        }
    }
    if failed {
        return None;
    }
    let hir = match patc::modules::link(&program) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{}", e);
            return None;
        }
    };
    // the std modules written in pat (std.dataframe) are pat definitions:
    // append them so the check sees them
    let hir = match patc::codegen::with_runtime_library(&hir) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{}: error: {}", entry.display(), e);
            return None;
        }
    };
    if let Err(e) = patc::codegen::check_program(&hir) {
        let file = patc::codegen::library_file_name(e.span.file).or_else(|| program.modules.get(e.span.file).map(|m| m.path.to_string_lossy().to_string())).unwrap_or_default();
        eprintln!("{}:{}:{}: error: {}", file, e.span.line, e.span.col, e.message);
        return None;
    }
    Some(program.modules.len())
}

fn cmd_fmt() -> ExitCode {
    let Some(p) = current_project() else { return ExitCode::FAILURE };
    let mut status = ExitCode::SUCCESS;
    let mut changed = 0;
    for f in project::project_files(&p) {
        let src = match std::fs::read_to_string(&f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: cannot read {}: {}", f.display(), e);
                status = ExitCode::FAILURE;
                continue;
            }
        };
        let (text, crlf) = patc::fmt::read_line_ends(src.clone(), cfg!(windows));
        match patc::fmt::format_source(&text) {
            Ok(out) => {
                let out = patc::fmt::with_line_ends(out, crlf);
                if out != src {
                    if let Err(e) = std::fs::write(&f, out) {
                        eprintln!("error: cannot write {}: {}", f.display(), e);
                        status = ExitCode::FAILURE;
                    } else {
                        changed += 1;
                    }
                }
            }
            Err(e) => {
                eprintln!("{}:{}", f.display(), e);
                status = ExitCode::FAILURE;
            }
        }
    }
    println!("formatted {} file(s)", changed);
    status
}

/// `pat test [--interp] [files]`: every module-level `test_*` function
/// of the given files (default: every file of the project), each run in
/// a process of its own: forked from its file's one compile (a `--file`
/// child, `run_test_file`: the fast path, one compile for any number of
/// tests), or a `--one` child with the test as the program's entry (a
/// compile a test, every core to each). The `--one` child serves a file
/// the generated `main` cannot call the tests of, `--interp`, and a file
/// whose program loads a foreign library not known to be fork-safe
/// (`loads_foreign_library`): a forked child keeps the library's memory
/// but not what the library set up outside it (Metal's Mach ports and
/// threads, a driver's state), so its first call into the library can
/// fail at random. A test is forked only from a program that loads no
/// foreign library, or whose package natives all say `fork_safe =
/// "true"`. The parent plans that from the manifest and the linked
/// program, before any child starts: loading the libraries to find out
/// would put them in this process, and a `--file` child that found out
/// after its own compile would have paid the compile for nothing. A test passes when it
/// returns; a panic, a failed `assert`, an escaping error or a crash
/// fails it, and its output is shown.
fn cmd_test(args: &[String]) -> ExitCode {
    let mut interp = false;
    let mut one = None;
    let mut per_file = false;
    // `--jobs N`: at most N tests at once (the cores by default); a
    // `--file` child's own share
    let mut jobs_given: Option<usize> = None;
    let mut files = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--interp" => interp = true,
            // the child sides: one test of one file, or every test of
            // one file from one compile, `--jobs` at once
            "--one" if i + 1 < args.len() => {
                i += 1;
                one = Some(args[i].clone());
            }
            "--file" => per_file = true,
            "--jobs" if i + 1 < args.len() => {
                i += 1;
                jobs_given = Some(args[i].parse().unwrap_or(1).max(1));
            }
            a => files.push(a.to_string()),
        }
        i += 1;
    }
    if let Some(name) = one {
        return run_file_stacked(files.first(), &[], interp, Some(&name));
    }
    if per_file {
        let Some(file) = files.first() else { return ExitCode::FAILURE };
        #[cfg(unix)]
        return run_test_file(file, jobs_given.unwrap_or(1));
        // (a batch is the JIT's: `--interp` starts none)
        #[cfg(windows)]
        return run_file_stacked(Some(file), &[], true, None);
    }
    if files.is_empty() {
        let Some(p) = current_project() else { return ExitCode::FAILURE };
        warn_commit_pin(&p);
        files = project::project_files(&p).iter().map(|f| f.to_string_lossy().to_string()).collect();
    }
    // the git dependencies of the files' projects, fetched once here
    let mut fetched: HashSet<PathBuf> = HashSet::new();
    for f in &files {
        let found = match project::find_project(Path::new(f)) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{}", e);
                return ExitCode::FAILURE;
            }
        };
        if let Some(p) = found {
            if fetched.insert(p.root.clone()) && !fetch_deps(&p) {
                return ExitCode::FAILURE;
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let shown = |f: &str| Path::new(f).strip_prefix(&cwd).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| f.to_string());
    // discovery: a file that does not load is a failure of its own
    let mut cases: Vec<(String, String)> = Vec::new();
    let mut broken: Vec<(String, String)> = Vec::new();
    // the units of work: a file's tests from one compile (a child that
    // forks one process a test), or one test from its own compile (the
    // interpreter; a file whose tests the generated `main` cannot call;
    // a program with a foreign library loaded)
    let mut units: Vec<Vec<usize>> = Vec::new();
    for f in &files {
        match test_functions(Path::new(f)) {
            Ok((names, batch, foreign)) => {
                let first = cases.len();
                cases.extend(names.into_iter().map(|n| (f.clone(), n)));
                if batch && !foreign && !interp && cases.len() > first {
                    units.push((first..cases.len()).collect());
                } else {
                    units.extend((first..cases.len()).map(|k| vec![k]));
                }
            }
            Err(e) => broken.push((shown(f), e)),
        }
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("error: cannot find the pat executable: {}", e);
            return ExitCode::FAILURE;
        }
    };
    // the files' native libraries, built once here: the children load
    // them (cargo replaces its outputs even when fresh, so builds run by
    // parallel children would see them missing)
    let mut built: Vec<project::Native> = Vec::new();
    for f in &files {
        let Ok(Some(p)) = project::find_project(Path::new(f)) else { continue };
        let natives = match project::natives(&p) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{}", e);
                return ExitCode::FAILURE;
            }
        };
        for n in natives {
            if built.contains(&n) {
                continue;
            }
            if let Err(e) = n.build() {
                eprintln!("error: {}", e);
                return ExitCode::FAILURE;
            }
            built.push(n);
        }
    }
    // each case in its own process, as many at once as there are cores:
    // a file's child runs `jobs` of its tests at once
    let results: Vec<std::sync::Mutex<Option<(bool, String)>>> = cases.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let cores = jobs_given.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
    // the long units first: a file's batch, then the single tests; the
    // batches share the cores, each running `jobs` of its tests at once
    units.sort_by_key(|u| u.len() == 1);
    let batches = units.iter().filter(|u| u.len() > 1).count();
    let workers = cores.min(units.len().max(1));
    let jobs = (cores / batches.clamp(1, cores)).max(1);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let u = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(unit) = units.get(u) else { break };
                let (file, name) = &cases[unit[0]];
                let mut cmd = std::process::Command::new(&exe);
                cmd.arg("test");
                if !built.is_empty() {
                    cmd.env("PAT_NATIVE_BUILT", "1");
                }
                if interp {
                    cmd.arg("--interp");
                }
                let batched = unit.len() > 1;
                if batched {
                    cmd.args(["--file", "--jobs", &jobs.to_string(), file]);
                } else {
                    cmd.args(["--one", name, file]);
                }
                match cmd.output() {
                    Ok(out) if batched => {
                        let mut got = test_records(&out.stdout);
                        // what the file's child said outside the records:
                        // its load or compile error, every test's failure
                        let mut rest = String::from_utf8_lossy(&got.1).to_string();
                        rest.push_str(&String::from_utf8_lossy(&out.stderr));
                        if out.status.code().is_none() {
                            rest.push_str(&format!("(terminated: {})\n", out.status));
                        }
                        for (n, &k) in unit.iter().enumerate() {
                            let r = match got.0.remove(&n) {
                                Some((code, text)) => {
                                    #[cfg_attr(windows, allow(unused_mut))]
                                    let mut text = String::from_utf8_lossy(&text).to_string();
                                    #[cfg(unix)]
                                    if code < 0 {
                                        use std::os::unix::process::ExitStatusExt;
                                        text.push_str(&format!("(terminated: {})\n", std::process::ExitStatus::from_raw(-code)));
                                    }
                                    (code == 0, text)
                                }
                                None => (false, if rest.is_empty() { "the test did not run\n".to_string() } else { rest.clone() }),
                            };
                            *results[k].lock().unwrap() = Some(r);
                        }
                    }
                    Ok(out) => {
                        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
                        text.push_str(&String::from_utf8_lossy(&out.stderr));
                        if out.status.code().is_none() {
                            text.push_str(&format!("(terminated: {})\n", out.status));
                        }
                        *results[unit[0]].lock().unwrap() = Some((out.status.success(), text));
                    }
                    Err(e) => {
                        for &k in unit {
                            *results[k].lock().unwrap() = Some((false, format!("cannot run the test: {}\n", e)));
                        }
                    }
                }
            });
        }
    });
    let mut failures: Vec<(String, String)> = broken.clone();
    for (file, _) in &broken {
        println!("{} ... ERROR", file);
    }
    let mut passed = 0;
    for ((file, name), r) in cases.iter().zip(results) {
        let (ok, text) = r.into_inner().unwrap().unwrap_or((false, String::new()));
        let id = format!("{}::{}", shown(file), name);
        println!("{} ... {}", id, if ok { "ok" } else { "FAILED" });
        if ok {
            passed += 1;
        } else {
            failures.push((id, text));
        }
    }
    for (id, text) in &failures {
        println!("\n---- {} ----\n{}", id, text.trim_end());
    }
    println!(
        "\n{} passed, {} failed{}",
        passed,
        failures.len(),
        if broken.is_empty() { String::new() } else { format!(" ({} file(s) did not load)", broken.len()) }
    );
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The test functions of a file (which must load and check): its
/// module-level `def test_*()`, in source order. A `test_` function that takes parameters, value or type
/// parameters, or is `async` is an error (the runner calls it bare).
/// With them, whether one compile can run them all (`test_dispatcher`),
/// and whether the program loads a foreign library into the process that
/// compiles it that is not known to be fork-safe (`loads_foreign_library`:
/// then no test is forked from it).
fn test_functions(path: &Path) -> Result<(Vec<String>, bool, bool), String> {
    let program = patc::modules::load_program_auto(path, &|_| None).map_err(|e| e.to_string())?;
    // a file that does not check is reported once, not once per test;
    // it is checked as `pat run` checks it, with the runtime library (a
    // std module's methods are pat definitions there)
    let hir = patc::modules::link(&program).map_err(|e| e.to_string())?;
    let hir = patc::codegen::with_runtime_library(&hir).map_err(|e| format!("{}: error: {}", path.display(), e))?;
    if let Err(e) = patc::codegen::check_program(&hir) {
        let file = patc::codegen::library_file_name(e.span.file).or_else(|| program.modules.get(e.span.file).map(|m| m.path.to_string_lossy().to_string())).unwrap_or_default();
        return Err(format!("{}:{}:{}: error: {}", file, e.span.line, e.span.col, e.message));
    }
    let foreign = loads_foreign_library(path, patc::codegen::hir_uses_gpu(&hir));
    let Some(entry) = program.modules.iter().find(|m| m.key.is_empty()) else { return Ok((Vec::new(), false, foreign)) };
    let mut out = Vec::new();
    for s in &entry.ast.stmts {
        if let patc::ast::StmtKind::FuncDef(f) = &s.kind {
            if !f.name.starts_with("test_") {
                continue;
            }
            if !f.params.is_empty() || !f.type_params.is_empty() || f.is_async {
                return Err(format!(
                    "{}:{}: error: test function `{}` takes no parameters and is not async (the runner calls it bare)",
                    path.display(),
                    s.span.line,
                    f.name
                ));
            }
            out.push(f.name.clone());
        }
    }
    Ok((out, test_dispatcher(&entry.ast).is_some(), foreign))
}

/// The process runs a test that `@panics("text")`, if its decorators say so.
fn expect_panic(f: Option<&[patc::ast::Decorator]>) {
    if let Some(text) = f.and_then(patc::check::decorators::expected_panic) {
        let text = std::ffi::CString::new(text).unwrap_or_default();
        unsafe { pat_expect_panic(text.as_ptr()) };
    }
}

/// The decorators of a module's functions, by their names.
fn decorators_of<'a>(m: &'a patc::ast::Module, name: &str) -> Option<&'a [patc::ast::Decorator]> {
    m.stmts.iter().find_map(|s| match &s.kind {
        patc::ast::StmtKind::FuncDef(f) if f.name == name => Some(f.decorators.as_slice()),
        _ => None,
    })
}

/// The `main` that runs any one of a file's tests: appended to the file,
/// it calls the test whose number `pat_test_case()` gives (set in each
/// process `run_test_file` forks), and throws what the tests throw. With
/// it, the file's test names in source order. None when the file has a
/// `main` of its own, or a test takes parameters, returns a value or
/// throws a type other than a plain name: each of those tests runs from a
/// compile of its own, as the program's entry.
fn test_dispatcher(m: &patc::ast::Module) -> Option<(Vec<String>, String)> {
    use patc::ast::{StmtKind, TypeExpr};
    let mut names = Vec::new();
    let mut throws: Vec<String> = Vec::new();
    for s in &m.stmts {
        let StmtKind::FuncDef(f) = &s.kind else { continue };
        if f.name == "main" {
            return None;
        }
        if !f.name.starts_with("test_") {
            continue;
        }
        if !f.params.is_empty() || !f.type_params.is_empty() || f.is_async {
            return None;
        }
        match &f.ret {
            None => {}
            Some(TypeExpr::Name(n)) if n == "none" || n == "Never" => {}
            Some(_) => return None,
        }
        for t in &f.throws {
            let TypeExpr::Name(n) = t else { return None };
            if !throws.contains(n) {
                throws.push(n.clone());
            }
        }
        names.push(f.name.clone());
    }
    if names.is_empty() {
        return None;
    }
    let mut src = String::from("\n\nextern \"C\":\n    fn pat_test_case() -> int\n\n\ndef main()");
    if !throws.is_empty() {
        src.push_str(&format!(" throws {}", throws.join(", ")));
    }
    src.push_str(":\n    \"\"\"The test pat test asks for.");
    if !throws.is_empty() {
        src.push('\n');
        for t in &throws {
            src.push_str(&format!("\n    throws {}: a test's.", t));
        }
        src.push_str("\n    ");
    }
    src.push_str("\"\"\"\n    var k = 0\n    unsafe:\n        k = pat_test_case()\n");
    for (n, name) in names.iter().enumerate() {
        src.push_str(&format!("    {} k == {}:\n        {}()\n", if n == 0 { "if" } else { "elif" }, n, name));
    }
    Some((names, src))
}

/// The record a `--file` child writes for each test: the marker, the
/// test's number, its exit code (minus the wait status of a signal) and the
/// output's length, a newline, then its output (stdout and stderr).
const TEST_RECORD: &[u8] = b"\x1ePAT-TEST ";

/// A `--file` child's records by test number, and what it wrote outside
/// them.
fn test_records(out: &[u8]) -> (std::collections::HashMap<usize, (i32, Vec<u8>)>, Vec<u8>) {
    let mut recs = std::collections::HashMap::new();
    let mut rest = Vec::new();
    let mut at = 0;
    while at < out.len() {
        let Some(m) = out[at..].windows(TEST_RECORD.len()).position(|w| w == TEST_RECORD) else {
            rest.extend_from_slice(&out[at..]);
            break;
        };
        rest.extend_from_slice(&out[at..at + m]);
        let head = at + m + TEST_RECORD.len();
        // a header is exactly `n code len`, n and len not negative and
        // code an i32; anything else is the test's own output
        let header = out[head..].iter().position(|&b| b == b'\n').and_then(|nl| {
            let text = std::str::from_utf8(&out[head..head + nl]).ok()?;
            let fields: Vec<&str> = text.split(' ').collect();
            let [n, code, len] = fields[..] else { return None };
            Some((nl, n.parse::<usize>().ok()?, code.parse::<i32>().ok()?, len.parse::<usize>().ok()?))
        });
        let Some((nl, n, code, len)) = header else {
            rest.extend_from_slice(&out[at + m..head]);
            at = head;
            continue;
        };
        let body = head + nl + 1;
        let end = body.saturating_add(len).min(out.len());
        recs.insert(n, (code, out[body..end].to_vec()));
        at = end;
    }
    (recs, rest)
}

/// `pat test --file FILE --jobs J`: the file compiled once, with
/// `test_dispatcher`'s `main`, then each test in a process forked from
/// this one (`jobs` at once), its output caught in a file; a record a
/// test on stdout (`test_records`). Only for a program that loads no
/// foreign library, or only natives that say `fork_safe = "true"`
/// (`loads_foreign_library`, decided by the parent).
#[cfg(unix)]
fn run_test_file(path: &str, jobs: usize) -> ExitCode {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read {}: {}", path, e);
            return ExitCode::FAILURE;
        }
    };
    let ast = patc::lexer::lex(&src).ok().and_then(|t| patc::parser::parse(t).ok());
    let Some((names, main)) = ast.as_ref().and_then(test_dispatcher) else {
        eprintln!("error: {}: its tests cannot run from one compile", path);
        return ExitCode::FAILURE;
    };
    let overlay = format!("{}{}", src, main);
    let (program, opts) = match load_file(path, Some(&overlay)) {
        Ok(x) => x,
        Err(code) => return code,
    };
    // the tests run in forked children: this process stays on one thread
    patc::lir::to_clif::compile_on_this_thread();
    let (hir, types) = match checked(path, &program, false, None) {
        Ok(x) => x,
        Err(code) => return code,
    };
    let program = match jit_compile(path, &hir, &types, &opts) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let argv0 = std::ffi::CString::new(path).unwrap_or_default();
    let argv = [argv0.as_ptr()];
    let mut out = std::io::stdout().lock();
    let dir = std::env::temp_dir();
    let mut running: Vec<(i32, usize, PathBuf)> = Vec::new();
    let mut next = 0;
    loop {
        while running.len() < jobs && next < names.len() {
            let k = next;
            next += 1;
            let file = dir.join(format!("pat-test-{}-{}.out", std::process::id(), k));
            let sink = match std::fs::File::create(&file) {
                Ok(f) => f,
                Err(e) => {
                    let text = format!("cannot catch the test's output in {}: {}\n", file.display(), e);
                    let _ = write!(out, "\x1ePAT-TEST {} 1 {}\n{}", k, text.len(), text);
                    continue;
                }
            };
            let _ = out.flush();
            // the child runs the compiled program, its output in `sink`
            let pid = unsafe { fork() };
            if pid == 0 {
                unsafe {
                    dup2(sink.as_raw_fd(), 1);
                    dup2(sink.as_raw_fd(), 2);
                    pat_set_test_case(k as i64);
                    expect_panic(ast.as_ref().and_then(|m| decorators_of(m, &names[k])));
                    let code = pat_jit_run(program.init, program.main, program.main_throws as i64, 1, argv.as_ptr());
                    fflush(std::ptr::null_mut());
                    pat_test_end();
                    _exit(code);
                }
            }
            if pid < 0 {
                let text = "cannot fork the test's process\n";
                let _ = write!(out, "\x1ePAT-TEST {} 1 {}\n{}", k, text.len(), text);
                let _ = std::fs::remove_file(&file);
                continue;
            }
            running.push((pid, k, file));
        }
        if running.is_empty() {
            break;
        }
        let mut status = 0;
        let pid = unsafe { waitpid(-1, &mut status, 0) };
        let Some(at) = running.iter().position(|r| r.0 == pid) else {
            if pid < 0 {
                break;
            }
            continue;
        };
        let (_, k, file) = running.swap_remove(at);
        // exited: its code; killed: minus the wait status's low byte (the
        // signal, and whether it dumped core)
        let code = if status & 0x7f == 0 { (status >> 8) & 0xff } else { -(status & 0xff) };
        let text = std::fs::read(&file).unwrap_or_default();
        let _ = std::fs::remove_file(&file);
        let _ = write!(out, "\x1ePAT-TEST {} {} {}\n", k, code, text.len());
        let _ = out.write_all(&text);
    }
    let _ = out.flush();
    // the compiled code stays mapped until the process exits
    std::mem::forget(program);
    ExitCode::SUCCESS
}

/// Make the function `name` the program's entry: renamed `main`, it
/// replaces the program's own `main`.
fn enter_at(hir: &mut patc::hir::HirModule, name: &str) {
    use patc::hir::HirStmtKind;
    // the function itself, not a copy: a copy would share its spans, and
    // the checker's types are keyed by span (two typings of one literal
    // leave its type unknown: a `uint64` above 2^63 read as an `int`)
    let Some(at) = hir.stmts.iter().position(|s| matches!(&s.kind, HirStmtKind::FuncDef(f) if f.name == name)) else {
        return;
    };
    let mut entry = hir.stmts.remove(at);
    hir.stmts.retain(|s| !matches!(&s.kind, HirStmtKind::FuncDef(f) if f.name == "main"));
    if let HirStmtKind::FuncDef(f) = &mut entry.kind {
        f.name = "main".to_string();
        // (the runner's word: read from the source)
        f.decorators.retain(|d| d.name != patc::check::decorators::PANICS);
    }
    hir.stmts.push(entry);
}

/// Does compiling this file's program load a foreign library that is not
/// known to be usable by a forked process (the sites of `link_library`,
/// the ones `load_file` and `checked` run for it)? std.gpu's shim when
/// the linked program uses it (`uses_gpu`), a project's `[build] link`
/// libraries (nothing is known of them), and the package natives whose
/// manifest does not say `fork_safe = "true"` (`Native::fork_safe`: the
/// author's word, whatever the native names; a project whose natives
/// are plain code says it to keep its tests at one compile).
/// Libraries the compiled program opens itself, libpython and the
/// system's BLAS, load in the process that runs it, after any fork.
fn loads_foreign_library(path: &Path, uses_gpu: bool) -> bool {
    if uses_gpu {
        return true;
    }
    let Ok(Some(p)) = patc::project::find_project(path) else { return false };
    !p.build.link.is_empty() || patc::project::natives(&p).map_or(false, |ns| ns.iter().any(|n| !n.fork_safe && !n.paths().1.is_empty()))
}

/// Load a shared library for the program's `extern "C"` declarations,
/// like `patc --link`: a path (`./libgeo.dylib`), or a name looked up as
/// `lib<name>.dylib` / `lib<name>.so` (`<name>.dll` or `lib<name>.dll` on
/// Windows) in the current directory, then in the system's library path.
fn link_library(name: &str) -> Result<(), String> {
    let mut candidates = Vec::new();
    if name.contains('/') || name.ends_with(".so") || name.ends_with(".dylib") {
        candidates.push(name.to_string());
    } else if cfg!(windows) {
        if name.contains('\\') || name.to_lowercase().ends_with(".dll") {
            candidates.push(name.to_string());
        } else {
            candidates.extend([format!(".\\{}.dll", name), format!(".\\lib{}.dll", name), format!("{}.dll", name)]);
        }
    } else {
        for ext in ["dylib", "so"] {
            candidates.push(format!("./lib{}.{}", name, ext));
            candidates.push(format!("lib{}.{}", name, ext));
        }
    }
    for c in &candidates {
        if patc::interp::ffi::load_library(c).is_some() {
            return Ok(());
        }
    }
    Err(format!("--link {}: no shared library found (tried {})", name, candidates.join(", ")))
}

/// Run a file; `entry` names the function that stands in for `main`
/// (`pat test` runs one test function this way).
/// The interpreter's stack: it recurses in Rust for each pat call, a few
/// kilobytes a level, so the main thread's 8 MB held a few hundred
/// levels of pat recursion (a JSON text nested 512 deep overflowed it).
/// Reserved address space: memory is used only as deep as a program goes.
const INTERP_STACK: usize = 1 << 30;

/// `run_file`, the interpreter on a thread of INTERP_STACK (a compiled
/// program runs on the main thread: a GUI library may need it).
fn run_file_stacked(path: Option<&String>, script_args: &[String], interp_mode: bool, entry: Option<&str>) -> ExitCode {
    if !interp_mode {
        return run_file(path, script_args, interp_mode, entry);
    }
    let path = path.cloned();
    let script_args = script_args.to_vec();
    let entry = entry.map(|e| e.to_string());
    let worker = std::thread::Builder::new()
        .name("main".to_string())
        .stack_size(INTERP_STACK)
        .spawn(move || run_file(path.as_ref(), &script_args, true, entry.as_deref()));
    match worker {
        // a panic of the interpreter itself: Rust's panic hook has
        // written its message and place as the thread unwound
        Ok(h) => h.join().unwrap_or(ExitCode::FAILURE),
        Err(e) => {
            eprintln!("error: the interpreter's thread: {}", e);
            ExitCode::FAILURE
        }
    }
}

/// A program file loaded as `pat run` loads it: its project's build
/// options, `--link` libraries and native libraries (built, or built by
/// a `pat test` parent) loaded into the process, its modules read
/// (`overlay`: the entry's source in place of the file's), each linted.
/// The errors are reported here.
fn load_file(path: &str, overlay: Option<&str>) -> Result<(patc::modules::Program, patc::codegen::BuildOptions), ExitCode> {
    // a readable file (the module loader reads it again, with imports)
    if let Err(e) = std::fs::read_to_string(path) {
        eprintln!("error: cannot read {}: {}", path, e);
        return Err(ExitCode::FAILURE);
    }
    // Run the full check (type + borrow) before interpreting: both modes
    // share the checked IR, so the ownership guarantees hold in the
    // interpreter too (ROADMAP locked decision). The prototype interp
    // keeps its runtime checks as a safety net.
    // the module loader: the entry file and, transitively, its imports
    // (spec/modules.md); each file is linted (docstrings)
    let mut jit_opts = patc::codegen::BuildOptions::default();
    let project = match patc::project::find_project(std::path::Path::new(path)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            return Err(ExitCode::FAILURE);
        }
    };
    if let Some(p) = project {
        warn_commit_pin(&p);
        // the manifest's [build] applies to `pat run` too: the overflow
        // checks and the extern C libraries to load
        jit_opts = project_build_opts(&p);
        for lib in &p.build.link {
            if let Err(e) = link_library(lib) {
                eprintln!("error: {}", e);
                return Err(ExitCode::FAILURE);
            }
        }
        // the packages' native libraries, built and loaded
        let natives = match patc::project::natives(&p) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{}", e);
                return Err(ExitCode::FAILURE);
            }
        };
        for n in natives {
            // a `pat test` child: its parent built the library
            let built = if std::env::var_os("PAT_NATIVE_BUILT").is_some() { Ok(n.paths()) } else { n.build() };
            let loaded = built.and_then(|(_, shared)| shared.iter().try_for_each(|so| link_library(&so.to_string_lossy())));
            if let Err(e) = loaded {
                eprintln!("error: {}", e);
                return Err(ExitCode::FAILURE);
            }
        }
    }
    let entry_path = patc::paths::canonical_or_same(Path::new(path));
    let read = |p: &Path| match overlay {
        Some(src) if patc::paths::canonical(p).map(|c| c == entry_path).unwrap_or(false) => Some(src.to_string()),
        _ => None,
    };
    let program = match patc::modules::load_program_auto(std::path::Path::new(path), &read) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            return Err(ExitCode::FAILURE);
        }
    };
    let mut lint_failed = false;
    for m in &program.modules {
        let p = m.path.to_string_lossy().to_string();
        if patc::lint::report_all(&p, &patc::lint::check_module(&m.ast)) {
            lint_failed = true;
        }
    }
    if lint_failed {
        return Err(ExitCode::FAILURE);
    }
    Ok((program, jit_opts))
}

/// The loaded program linked, with the runtime library (the pure-pat std
/// modules for the interpreter), checked; `entry` names the function that
/// stands in for `main`. A compiled program gets std.gpu's shim loaded
/// when it uses it. The errors are reported here.
fn checked(path: &str, program: &patc::modules::Program, interp_mode: bool, entry: Option<&str>) -> Result<(patc::hir::HirModule, patc::check::ExprTypes), ExitCode> {
    // std.pty has no part in the interpreter, the only mode Windows has
    #[cfg(windows)]
    for m in &program.modules {
        for s in &m.ast.stmts {
            use patc::ast::StmtKind::{Import, ImportFrom};
            if matches!(&s.kind, Import { path, .. } | ImportFrom { path, .. } if *path == ["std", "pty"]) {
                eprintln!("{}:{}:{}: error: {}", m.path.display(), s.span.line, s.span.col, win::unsupported_text("std.pty"));
                return Err(ExitCode::FAILURE);
            }
        }
    }
    let t0 = std::time::Instant::now();
    let mut hir_module = match patc::modules::link(program) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{}", e);
            return Err(ExitCode::FAILURE);
        }
    };
    if let Some(name) = entry {
        enter_at(&mut hir_module, name);
    }
    // append the runtime library once, here: the std prelude names are
    // checker builtins, but the std modules written in pat (std.dataframe)
    // are pat definitions the check and both run modes need. The
    // interpreter has native builtins for the intrinsic-based modules, so
    // it gets only the pure-pat ones (they must not call __ intrinsics)
    let report = |e: patc::check::TypeError| {
        let file = patc::codegen::library_file_name(e.span.file).or_else(|| program.modules.get(e.span.file).map(|m| m.path.to_string_lossy().to_string())).unwrap_or_else(|| path.to_string());
        eprintln!("{}:{}:{}: error: {}", file, e.span.line, e.span.col, e.message);
        ExitCode::FAILURE
    };
    if interp_mode && patc::codegen::has_promises(&hir_module) {
        // checked on what the compiled modes run, for the same answer
        let full = patc::codegen::with_runtime_library(&hir_module).map_err(|e| {
            eprintln!("{}: error: {}", path, e);
            ExitCode::FAILURE
        })?;
        patc::codegen::check_program(&full).map_err(report)?;
    }
    let hir_module = if interp_mode {
        match patc::codegen::with_interp_std_modules(&hir_module) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{}: error: {}", path, e);
                return Err(ExitCode::FAILURE);
            }
        }
    } else {
        match patc::codegen::with_runtime_library(&hir_module) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{}: error: {}", path, e);
                return Err(ExitCode::FAILURE);
            }
        }
    };
    patc::phase_time("link and library", t0);
    let t0 = std::time::Instant::now();
    let types = match patc::check::check_typed(&hir_module) {
        Ok(t) => t,
        Err(e) => return Err(report(e)),
    };
    patc::phase_time("check", t0);
    // std.parquet: its shim, loaded into the process for the JIT and the
    // interpreter (whose read_parquet and write_parquet raise IoError, but
    // whose extern declarations resolve when the module loads)
    // (on Windows those declarations need no library: src/interp/ffi.rs)
    if !cfg!(windows) && patc::codegen::hir_uses_parquet(&hir_module) {
        let loaded = patc::codegen::parquet_shim_dylib().and_then(|p| link_library(&p.to_string_lossy()));
        if let Err(e) = loaded {
            eprintln!("{}: error: {}", path, e);
            return Err(ExitCode::FAILURE);
        }
    }
    if !interp_mode {
        // std.gpu: its shim, loaded into the process for the JIT
        if patc::codegen::hir_uses_gpu(&hir_module) {
            let loaded = patc::codegen::gpu_shim_dylib()
                .and_then(|p| link_library(&p.to_string_lossy()));
            if let Err(e) = loaded {
                eprintln!("{}: error: {}", path, e);
                return Err(ExitCode::FAILURE);
            }
        }
    }
    Ok((hir_module, types))
}

fn run_file(path: Option<&String>, script_args: &[String], interp_mode: bool, entry: Option<&str>) -> ExitCode {
    let Some(path) = path else {
        eprintln!("usage: pat run <file.pat> [args...]");
        return ExitCode::FAILURE;
    };
    let t0 = std::time::Instant::now();
    #[cfg_attr(windows, allow(unused_variables))]
    let (program, jit_opts) = match load_file(path, None) {
        Ok(x) => x,
        Err(code) => return code,
    };
    patc::phase_time("load and parse", t0);
    let (hir_module, types) = match checked(path, &program, interp_mode, entry) {
        Ok(x) => x,
        Err(code) => return code,
    };
    if let Some(name) = entry {
        expect_panic(program.modules.iter().find(|m| m.key.is_empty()).and_then(|m| decorators_of(&m.ast, name)));
    }
    #[cfg(unix)]
    if !interp_mode {
        return run_jit(path, &hir_module, &types, script_args, &jit_opts);
    }
    let mut interp = Interp::new();
    interp.set_argv(script_args.to_vec());
    interp.set_live();
    // interpret the lowered MIR (explicit ownership ops, statically
    // computed drop lists) — every construct lowers
    // the checker's types reach the interpreter through the literals
    // (a literal of a fixed-width type carries its value at that type)
    let result = match patc::mir::lower_typed(&hir_module, Some(&types)) {
        Ok(mir_module) => interp.run_mir(&mir_module),
        Err(e) => {
            eprintln!("{}", e.report(path));
            std::process::exit(1);
        }
    };
    match result {
        Ok(()) => {
            interp.emit_output();
            // a failed task never joined is reported, never swallowed
            for line in interp.detached_report() {
                eprintln!("{}", line);
            }
            ExitCode::from(interp.exit_code.unwrap_or(0) as u8)
        }
        Err(sig) => {
            // the program's own error is the one to report
            let _ = interp.write_output();
            // panics are reported at the runtime boundary, without the
            // "error:" prefix (they are not catchable declared errors)
            let msg = interp.signal_message(&sig);
            if matches!(sig, Signal::Panic(_)) {
                eprintln!("{}", msg);
                let text = std::ffi::CString::new(msg.strip_prefix("panic: ").unwrap_or(&msg)).unwrap_or_default();
                if unsafe { pat_test_panicked(text.as_ptr()) } != 0 {
                    return ExitCode::SUCCESS;
                }
            } else {
                eprintln!("error: {}", msg);
            }
            ExitCode::FAILURE
        }
    }
}

/// The checked program compiled in memory, every `extern "C"` function
/// found in the process first. The errors are reported here.
#[cfg(unix)]
fn jit_compile(path: &str, hir_module: &patc::hir::HirModule, types: &patc::check::ExprTypes, opts: &patc::codegen::BuildOptions) -> Result<patc::codegen::JitProgram, ExitCode> {
    // every `extern "C"` function must be in the process (the JIT links
    // against it): say which one is missing, and how to load it
    for s in &hir_module.stmts {
        if let patc::hir::HirStmtKind::Extern { fns, .. } = &s.kind {
            for f in fns {
                if !patc::interp::ffi::process_has_symbol(&f.name) {
                    eprintln!(
                        "{}: error: extern function `{}` not found (load its library with `pat run --link <lib>`)",
                        path, f.name
                    );
                    return Err(ExitCode::FAILURE);
                }
            }
        }
    }
    patc::codegen::compile_jit_prepared(hir_module, types, opts).map_err(|e| {
        // an error at a construct of the program (`line:col: message`)
        // is reported like the checker's
        eprintln!("{}", patc::codegen::build_error_report(path, &e));
        ExitCode::FAILURE
    })
}

/// Compile the checked program in memory and run it in this process.
#[cfg(unix)]
fn run_jit(path: &str, hir_module: &patc::hir::HirModule, types: &patc::check::ExprTypes, script_args: &[String], opts: &patc::codegen::BuildOptions) -> ExitCode {
    let t0 = std::time::Instant::now();
    let program = match jit_compile(path, hir_module, types, opts) {
        Ok(p) => p,
        Err(code) => return code,
    };
    patc::phase_time("compile", t0);
    // argv[0] is the script (the program's argv() excludes it)
    let mut owned = vec![std::ffi::CString::new(path).unwrap_or_default()];
    for a in script_args {
        owned.push(std::ffi::CString::new(a.as_str()).unwrap_or_default());
    }
    let ptrs: Vec<*const std::os::raw::c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    let code = unsafe {
        pat_jit_run(program.init, program.main, program.main_throws as i64, ptrs.len() as i32, ptrs.as_ptr())
    };
    // the compiled code stays mapped until the process exits
    std::mem::forget(program);
    // the status's low 8 bits, as the system keeps of a compiled
    // program's (a main returning 256 ends with 0 there too)
    if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(code as u8)
    }
}

#[cfg(test)]
mod tests {
    /// A `--file` child's record stream: well-formed records by number;
    /// a marker with a header that is not exactly `n code len` (a test
    /// printing the marker itself) stays output; a length past the end
    /// takes what there is.
    #[test]
    fn test_records_are_total() {
        let mut out = Vec::new();
        out.extend_from_slice(b"before ");
        out.extend_from_slice(super::TEST_RECORD);
        out.extend_from_slice(b"0 0 3\nabc");
        out.extend_from_slice(super::TEST_RECORD);
        out.extend_from_slice(b"1 x 2 9\njunk ");
        out.extend_from_slice(super::TEST_RECORD);
        out.extend_from_slice(b"2 -6 18446744073709551615\ntail");
        let (recs, rest) = super::test_records(&out);
        assert_eq!(recs[&0], (0, b"abc".to_vec()));
        assert_eq!(recs[&2], (-6, b"tail".to_vec()));
        assert_eq!(recs.len(), 2);
        let mut want = b"before ".to_vec();
        want.extend_from_slice(super::TEST_RECORD);
        want.extend_from_slice(b"1 x 2 9\njunk ");
        assert_eq!(rest, want);
    }
}
